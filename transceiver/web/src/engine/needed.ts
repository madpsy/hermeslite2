// What the logbook still needs, and who is on the air now that would fill it: countries, CQ zones, US states or
// squares, not yet worked (or not yet confirmed) at all, on the band, in the mode, or on the band in the mode. From
// what the page has already: its own decoders and its skimmer, the spots, and PSK Reporter's reports of my signal.
// Pure: ui/Needed.tsx gives it the page's, and shows it.

import type { Entity } from './cty';
import type { Index } from './logfields';
import { bandOf } from './logfields';
import { WAE_PARENT } from './logstats';
import { grid4, logModeGroup, spotModeGroup, type ModeGroup } from './worked';

export type What = 'dxcc' | 'zone' | 'state' | 'grid';
export type Per = 'any' | 'band' | 'mode' | 'slot';
export type Until = 'worked' | 'confirmed';
export interface NeededCfg {
  what: What;
  per: Per;
  until: Until;
  /** The modes wanted: at least one. */
  modes: ModeGroup[];
}
export const DEFAULT_CFG: NeededCfg = { what: 'dxcc', per: 'band', until: 'worked', modes: ['CW', 'PHONE', 'DATA'] };
export const WHAT_NAME: Record<What, string> = { dxcc: 'Countries', zone: 'CQ zones', state: 'US states', grid: 'Squares' };
export const GROUP_NAME: Record<ModeGroup, string> = { CW: 'CW', PHONE: 'Phone', DATA: 'Data' };

export function cleanCfg(v: unknown): NeededCfg | undefined {
  if (!v || typeof v !== 'object') return undefined;
  const o = v as Record<string, unknown>;
  const one = <T extends string>(x: unknown, of: readonly T[], def: T): T => of.find((y) => y === x) ?? def;
  const modes = DEFAULT_CFG.modes.filter((m) => Array.isArray(o.modes) && o.modes.includes(m));
  return {
    what: one(o.what, ['dxcc', 'zone', 'state', 'grid'], 'dxcc'),
    per: one(o.per, ['any', 'band', 'mode', 'slot'], 'band'),
    until: one(o.until, ['worked', 'confirmed'], 'worked'),
    modes: modes.length ? modes : DEFAULT_CFG.modes,
  };
}

/** The 50 states of Worked All States. */
export const STATES: Record<string, string> = Object.fromEntries(
  (
    'AL Alabama,AK Alaska,AZ Arizona,AR Arkansas,CA California,CO Colorado,CT Connecticut,DE Delaware,FL Florida,GA Georgia,HI Hawaii,ID Idaho,IL Illinois,IN Indiana,IA Iowa,KS Kansas,KY Kentucky,LA Louisiana,ME Maine,MD Maryland,MA Massachusetts,MI Michigan,MN Minnesota,MS Mississippi,MO Missouri,MT Montana,NE Nebraska,NV Nevada,NH New Hampshire,NJ New Jersey,NM New Mexico,NY New York,NC North Carolina,ND North Dakota,OH Ohio,OK Oklahoma,OR Oregon,PA Pennsylvania,RI Rhode Island,SC South Carolina,SD South Dakota,TN Tennessee,TX Texas,UT Utah,VT Vermont,VA Virginia,WA Washington,WV West Virginia,WI Wisconsin,WY Wyoming'
  )
    .split(',')
    .map((s) => [s.slice(0, 2), s.slice(3)]),
);
const US = new Set(['United States', 'Alaska', 'Hawaii']);

/** A record's state as Worked All States counts it: '' not one of the 50 (DC counts as Maryland). */
export const cleanState = (s: string): string => {
  const t = s.trim().toUpperCase();
  return t === 'DC' ? 'MD' : t in STATES ? t : '';
};

export interface Lookups {
  entity(call: string): Entity | null;
  /** A locator heard from the call ('' none). */
  grid(call: string): string;
  /** A US station's state, where known ('' not). */
  state(call: string): string;
}

/** What a station would count as ('' not known, or none: a Dutch station has no US state). */
export function valueOf(what: What, call: string, e: Entity | null, L: Lookups, logged: { grid?: string; state?: string; cqz?: number } = {}): string {
  switch (what) {
    case 'dxcc':
      return e ? (WAE_PARENT[e.name] ?? e.name) : '';
    case 'zone': {
      const z = logged.cqz || e?.cq || 0;
      return z >= 1 && z <= 40 ? String(z) : '';
    }
    case 'state':
      if (!e || !US.has(e.name)) return '';
      return e.name === 'Alaska' ? 'AK' : e.name === 'Hawaii' ? 'HI' : cleanState(logged.state || L.state(call));
    case 'grid':
      return grid4(logged.grid ?? '') || grid4(L.grid(call));
  }
}

/** One of them, had: its bands, its modes, its bands in each mode. */
type Had = { bands: Set<string>; groups: Set<string>; slots: Set<string> };
export interface Table {
  what: What;
  worked: Map<string, Had>;
  confirmed: Map<string, Had>;
  /** The calls worked in each slot ("G4ABC|20m|CW"). */
  calls: Set<string>;
}

/** What logbook `book` has. */
export function tableOf(idx: Index, book: number, what: What, L: Lookups): Table {
  const t: Table = { what, worked: new Map(), confirmed: new Map(), calls: new Set() };
  const put = (m: Map<string, Had>, v: string, band: string, g: ModeGroup) => {
    let h = m.get(v);
    if (!h) m.set(v, (h = { bands: new Set(), groups: new Set(), slots: new Set() }));
    if (band) h.bands.add(band);
    h.groups.add(g);
    if (band) h.slots.add(`${band}|${g}`);
  };
  for (let i = 0; i < idx.id.length; i++) {
    if (idx.book[i] !== book) continue;
    const call = (idx.call[i] ?? '').toUpperCase();
    const band = idx.band[i] ?? '';
    const g = logModeGroup(idx.mode[i] ?? '');
    t.calls.add(`${call}|${band}|${g}`);
    const v = valueOf(what, call, L.entity(call), L, { grid: idx.grid[i], state: idx.state?.[i], cqz: idx.cqz?.[i] });
    if (!v) continue;
    put(t.worked, v, band, g);
    if (idx.conf?.[i]) put(t.confirmed, v, band, g);
  }
  return t;
}

/** Why it's needed: never had at all, not on this band, not in this mode, not on this band in this mode; or worked
 *  as asked and not confirmed. */
export type Why = 'new' | 'band' | 'mode' | 'slot' | 'confirm';

const lacks = (h: Had | undefined, per: Per, band: string, g: ModeGroup): Exclude<Why, 'confirm'> | null => {
  if (!h) return 'new';
  if (per === 'any') return null;
  if (per === 'mode') return h.groups.has(g) ? null : 'mode';
  if (!h.bands.has(band)) return 'band';
  return per === 'band' || h.slots.has(`${band}|${g}`) ? null : 'slot';
};

/** Whether `v` is needed on the band in the mode, and why (null: not). */
export function whyNeeded(t: Table, v: string, band: string, g: ModeGroup, cfg: Pick<NeededCfg, 'per' | 'until'>): Why | null {
  if (!v || !band) return null;
  const w = lacks(t.worked.get(v), cfg.per, band, g);
  if (w || cfg.until === 'worked') return w;
  return lacks(t.confirmed.get(v), cfg.per, band, g) ? 'confirm' : null;
}

/** What's needed, as it's called ("Japan", "zone 23", "Ohio", "JO22"). */
export const valueName = (what: What, v: string): string => (what === 'zone' ? `Zone ${v}` : what === 'state' ? (STATES[v] ?? v) : v);

/** Why, in words. */
export function whyText(why: Why, what: What, v: string, band: string, g: ModeGroup, per: Per): string {
  const n = valueName(what, v);
  const where = per === 'any' ? '' : per === 'mode' ? ` in ${GROUP_NAME[g]}` : per === 'band' ? ` on ${band}` : ` on ${band} in ${GROUP_NAME[g]}`;
  if (why === 'new') return `${n}: never worked`;
  if (why === 'confirm') return `${n}: worked${where}, not confirmed`;
  return `${n}: not worked${why === 'band' ? ` on ${band}` : why === 'mode' ? ` in ${GROUP_NAME[g]}` : ` on ${band} in ${GROUP_NAME[g]}`}`;
}
/** Why, as its badge. */
export const whyBadge = (why: Why, band: string, g: ModeGroup): string => (why === 'new' ? 'NEW' : why === 'confirm' ? 'QSL' : why === 'band' ? band : why === 'mode' ? GROUP_NAME[g] : `${band} ${GROUP_NAME[g]}`);

// ---------------------------------------------------------------------------------------------------------------
// Who is on the air

/** A station heard by this page's own decoders or skimmer. */
export interface HeardHere {
  call: string;
  hz: number;
  /** Where to tune for it (an FT dial). */
  tuneHz: number;
  mode: string;
  snr: number | null;
  at: number;
  cq: boolean;
  /** It was sending to me. */
  toMe: boolean;
  grid: string;
}

/** The latest of each station, band and mode heard here, for as long as it counts as on the air. */
export class OnAir {
  private m = new Map<string, HeardHere>();
  version = 0;

  add(h: HeardHere): void {
    const k = `${h.call}|${bandOf(h.hz)}|${h.mode}`;
    const was = this.m.get(k);
    if (was && was.at > h.at) return;
    this.m.delete(k);
    // (what it sent me stays known for the while it's listed)
    this.m.set(k, { ...h, toMe: h.toMe || (!!was?.toMe && h.at - was.at < HERE_MS), grid: h.grid || was?.grid || '' });
    if (this.m.size > 5000) this.m.delete(this.m.keys().next().value!);
    this.version++;
  }

  all(now: number): HeardHere[] {
    for (const [k, h] of this.m) if (now - h.at > HERE_MS) this.m.delete(k);
    return [...this.m.values()];
  }
}

/** Heard here, or spotted, this lately: on the air. */
export const HERE_MS = 10 * 60_000;
export const SPOT_MS = 15 * 60_000;
/** Reported my signal this lately: it hears me. */
export const HEARS_MS = 30 * 60_000;

/** A spot, as this needs one. */
export interface SpotIn {
  source: string;
  call: string;
  hz: number;
  mode: string;
  comment: string;
  spotter: string;
  timeMs: number;
  snr?: number;
}
export interface HearsMe {
  rx: string;
  band: string;
  snr: number | null;
  tMs: number;
}

/** A station that would fill a need. */
export interface Station {
  call: string;
  hz: number;
  tuneHz: number;
  mode: string;
  /** The last sign of it. */
  at: number;
  here?: { snr: number | null; at: number; cq: boolean; toMe: boolean };
  hears?: { snr: number | null; at: number };
  /** Its spots: how many, and the nearest spotter to here (km null: not known where; '' PSK Reporter's, near no one). */
  spots?: { n: number; by: string; km: number | null; at: number; snr: number | null };
  /** How likely it is to be worked, for the order. */
  reach: number;
}

export interface Need {
  key: string;
  value: string;
  band: string;
  group: ModeGroup;
  why: Why;
  iso2: string;
  /** The likeliest first. */
  stations: Station[];
  score: number;
}

export interface Inputs {
  here: readonly HeardHere[];
  spots: readonly SpotIn[];
  hearsMe: readonly HearsMe[];
  /** How far a spotter is, km (null: not known). */
  kmTo(spotter: string): number | null;
  /** Not to be listed: my own call, the never-answer list. */
  skip(call: string): boolean;
  /** Whether the radio can go there. */
  reachable(hz: number): boolean;
}

const SPOT_SOURCES = new Set(['cluster', 'rbn', 'pota', 'psk', 'tci']);
/** Modes nobody works a station in. */
const NOT_WORKED = new Set(['WSPR', 'BEACON', 'NCDXF']);
const isBeacon = (call: string, comment: string) => /\/(B|BCN)$/.test(call) || /\b(BEACON|NCDXF|QRT)\b/i.test(comment);

const WHY_SCORE: Record<Why, number> = { new: 100, band: 60, mode: 50, slot: 40, confirm: 20 };
/** Nearer spotters say more of what can be heard here. */
export const NEAR_KM = 1500;

/** How likely to be worked: it called me, it hears me, I hear it, it's heard near me; and how fresh the last sign is. */
export function reachOf(s: Omit<Station, 'reach'>, now: number): number {
  const base = s.here?.toMe ? 100 : s.hears && s.here ? 90 : s.hears ? 70 : s.here ? 60 : s.spots && s.spots.km !== null && s.spots.km <= NEAR_KM ? 30 : 10;
  return base - Math.min(20, Math.max(0, now - s.at) / 60_000);
}

export interface Result {
  needs: Need[];
  /** Stations left out because what they'd count as isn't known (a US station's state, a square never sent). */
  unknown: string[];
  /** Every station looked at. */
  stations: number;
}

/** What's needed with somebody on the air to fill it, the best first. */
export function neededNow(t: Table, cfg: NeededCfg, x: Inputs, L: Lookups, now: number): Result {
  const by = new Map<string, Omit<Station, 'reach'> & { group: ModeGroup; band: string; grid: string }>();
  const at = (call: string, hz: number, mode: string, when: number) => {
    const band = bandOf(hz);
    const group = spotModeGroup(mode, hz);
    if (!band || !cfg.modes.includes(group) || NOT_WORKED.has(mode) || !x.reachable(hz) || x.skip(call)) return null;
    const k = `${call}|${band}|${group}`;
    let s = by.get(k);
    if (!s) by.set(k, (s = { call, hz, tuneHz: hz, mode, at: when, group, band, grid: '' }));
    return s;
  };
  for (const h of x.here) {
    if (now - h.at > HERE_MS) continue;
    const s = at(h.call.toUpperCase(), h.hz, h.mode, h.at);
    if (!s || (s.here && s.here.at >= h.at)) continue;
    s.here = { snr: h.snr, at: h.at, cq: h.cq, toMe: h.toMe };
    Object.assign(s, { hz: h.hz, tuneHz: h.tuneHz, mode: h.mode, at: h.at, grid: h.grid });
  }
  for (const p of x.spots) {
    if (!SPOT_SOURCES.has(p.source) || now - p.timeMs > SPOT_MS || isBeacon(p.call.toUpperCase(), p.comment)) continue;
    const s = at(p.call.toUpperCase(), p.hz, p.mode.toUpperCase(), p.timeMs);
    if (!s) continue;
    const km = p.spotter ? x.kmTo(p.spotter) : null;
    const was = s.spots;
    const nearer = !was || (km ?? Infinity) < (was.km ?? Infinity) || ((km ?? Infinity) === (was.km ?? Infinity) && p.timeMs > was.at);
    s.spots = { n: (was?.n ?? 0) + 1, by: nearer ? p.spotter : was.by, km: nearer ? km : was.km, at: Math.max(p.timeMs, was?.at ?? 0), snr: nearer ? (p.snr ?? null) : was.snr };
    // (where the latest spot has it, unless it's heard here)
    if (!s.here && p.timeMs >= s.at) Object.assign(s, { hz: p.hz, tuneHz: p.hz, mode: p.mode.toUpperCase() || s.mode });
    s.at = Math.max(s.at, p.timeMs);
    if (!s.grid && p.source === 'psk') s.grid = grid4(p.comment.split(' ')[0] ?? '');
  }
  const hears = new Map<string, HearsMe>();
  for (const h of x.hearsMe) {
    if (now - h.tMs > HEARS_MS) continue;
    const k = `${h.rx.toUpperCase()}|${h.band}`;
    if ((hears.get(k)?.tMs ?? 0) < h.tMs) hears.set(k, h);
  }
  const needs = new Map<string, Need>();
  const unknown = new Set<string>();
  for (const s of by.values()) {
    const e = L.entity(s.call);
    const v = valueOf(cfg.what, s.call, e, L, { grid: s.grid });
    if (!v) {
      if ((cfg.what === 'state' && e && US.has(e.name)) || cfg.what === 'grid') unknown.add(s.call);
      continue;
    }
    const why = whyNeeded(t, v, s.band, s.group, cfg);
    // (worked there already, waiting for its confirmation: another QSO with it brings none)
    if (!why || (why === 'confirm' && t.calls.has(`${s.call}|${s.band}|${s.group}`))) continue;
    const h = hears.get(`${s.call}|${s.band}`);
    const { group, band, grid: _g, ...rest } = s;
    const st: Station = { ...rest, ...(h ? { hears: { snr: h.snr, at: h.tMs } } : {}), reach: 0 };
    st.reach = reachOf(st, now);
// (one never worked: one line for it, wherever it is)
    const key = why === 'new' || cfg.per === 'any' ? v : cfg.per === 'mode' ? `${v}|${group}` : cfg.per === 'slot' ? `${v}|${band}|${group}` : `${v}|${band}`;
    const n = needs.get(key);
    if (n) n.stations.push(st);
    else needs.set(key, { key, value: v, band, group, why, iso2: e?.iso2 ?? '', stations: [st], score: 0 });
  }
  const out = [...needs.values()];
  for (const n of out) {
    n.stations.sort((a, b) => b.reach - a.reach || a.call.localeCompare(b.call));
    n.score = WHY_SCORE[n.why] + n.stations[0]!.reach;
  }
  out.sort((a, b) => b.score - a.score || a.key.localeCompare(b.key));
  return { needs: out, unknown: [...unknown], stations: by.size };
}

/** The settings in a few words ("not worked on the band, CW and Phone"). */
export function cfgText(c: NeededCfg): string {
  const where: Record<Per, string> = { any: '', band: ' on the band', mode: ' in the mode', slot: ' on the band in the mode' };
  const modes = c.modes.length < DEFAULT_CFG.modes.length ? `, ${c.modes.map((m) => GROUP_NAME[m]).join(' and ')}` : '';
  return `not ${c.until}${where[c.per]}${modes}`;
}

/** The bands with somebody needed on them, in `order`. */
export const bandsOf = (needs: readonly Need[], order: readonly string[]): string[] => {
  const has = new Set(needs.flatMap((n) => n.stations.map((s) => bandOf(s.hz))));
  return order.filter((b) => has.has(b));
};

/** Those on the band ('' any) that the words are found in: a call, the country (zone, state, square), or the mode. */
export function narrow(needs: readonly Need[], what: What, band: string, words: string): Need[] {
  const w = words.trim().toLowerCase();
  if (!band && !w) return [...needs];
  const out: Need[] = [];
  for (const n of needs) {
    const named = valueName(what, n.value).toLowerCase().includes(w);
    const stations = n.stations.filter((s) => (!band || bandOf(s.hz) === band) && (named || s.call.toLowerCase().includes(w) || s.mode.toLowerCase() === w));
    if (stations.length) out.push({ ...n, stations });
  }
  return out;
}

/** The order kept while the operator is on the list: what was there where it was, what's new after it. */
export function steady(was: readonly string[], now: readonly Need[]): Need[] {
  const at = new Map(was.map((k, i) => [k, i]));
  return [...now].sort((a, b) => (at.get(a.key) ?? was.length) - (at.get(b.key) ?? was.length));
}

const ago = (ms: number) => (ms < 90_000 ? 'now' : `${Math.round(ms / 60_000)} min ago`);
const db = (s: number | null) => (s === null || !Number.isFinite(s) || s <= -99 ? '' : ` ${s > 0 ? '+' : s < 0 ? '−' : ''}${Math.abs(Math.round(s))} dB`);

/** The evidence for a station, in words, the best of it first. */
export function evidenceOf(s: Station, now: number): string[] {
  const out: string[] = [];
  if (s.here?.toMe) out.push(`called you${db(s.here.snr)}, ${ago(now - s.here.at)}`);
  if (s.hears) out.push(`hears you${db(s.hears.snr)}, ${ago(now - s.hears.at)}`);
  if (s.here && !s.here.toMe) out.push(`you hear it${db(s.here.snr)}${s.here.cq ? ' calling CQ' : ''}, ${ago(now - s.here.at)}`);
  if (s.spots) {
    const { by, km, n, at } = s.spots;
    const far = km === null ? '' : `, ${km < 100 ? 'near you' : `${(Math.round(km / 10 ** (km < 1000 ? 1 : 2)) * 10 ** (km < 1000 ? 1 : 2)).toLocaleString('en')} km from you`}`;
    out.push(`${by ? `spotted by ${by}${far}` : `reported to PSK Reporter${db(s.spots.snr)}`}${n > 1 ? ` and ${n - 1} more` : ''}, ${ago(now - at)}`);
  }
  return out;
}

/** What a call anywhere (a spot, a label, a decode) would fill, by the page's table: null nothing, or not known. For a
 *  mark on it. */
export function markOf(t: Table | null, cfg: NeededCfg, call: string, hz: number, mode: string, L: Lookups): { why: Why; badge: string; text: string } | null {
  if (!t || t.what !== cfg.what) return null;
  const band = bandOf(hz);
  const g = spotModeGroup(mode, hz);
  const v = valueOf(cfg.what, call.toUpperCase(), L.entity(call.toUpperCase()), L);
  const why = whyNeeded(t, v, band, g, cfg);
  if (!why || (why === 'confirm' && t.calls.has(`${call.toUpperCase()}|${band}|${g}`))) return null;
  return { why, badge: whyBadge(why, band, g), text: whyText(why, cfg.what, v, band, g, cfg.per) };
}
