// Watching what the station hears, for notifications: the rules, pure (ui/watchctl.ts joins them to the decoders,
// the skimmer, the spots, the logbook and the notification system).
//
// Everything heard comes in as a `Heard`: a decode from the skimmer or a decoder window (FT8, FT4, WSPR; CW, RTTY and PSK
// as text, read for CQs here), or a spot. Then:
//   the wanted list     DXCC entities wanted (bands, modes, calling CQ or heard at all, while still needed, heard me);
//   called me           a message to my call: an FT message to me, "MYCALL DE CALL" in CW or RTTY, my call said in a
//                       transcript (letters, digits or phonetics);
//   the watchlist       calls, prefixes ("VK9*") and grid squares named;
//   DXpeditions         a call on the announced list heard or spotted while it runs; its last day; QRT spotted;
//   band openings       a band filling with stations from a continent, against the hour before.

import { extractCallsignLocator, isCq, isValidCallsign, stepsOf } from './ftmsg';
import type { SpotWorked } from './worked';

export type Source = 'skimmer' | 'decoder' | 'spot';

/** One station heard (a decode or a spot). */
export interface Heard {
  /** As sent (capitals, /P and the like kept). */
  call: string;
  /** The ADIF band ('20m'), '' unknown. */
  band: string;
  /** FT8, FT4, FST4, WSPR, FST4W, CW, RTTY, PSK (any of them), JS8, SSB (any phone), or a spot's own. */
  mode: string;
  /** On the air, Hz. */
  hz: number;
  snr: number | null;
  /** When, ms. */
  at: number;
  source: Source;
  /** The decoder's receiver (decoder sources). */
  rx?: number;
  /** Calling CQ (or QRZ). */
  cq: boolean;
  /** A directed CQ's direction or activity ('DX', 'EU', 'POTA', 'TEST'...), '' none. */
  cqTo: string;
  grid: string;
  /** The message, or the spot's comment. */
  text: string;
  /** The decoder doubts it. */
  lowConfidence?: boolean;
}

// ---------------------------------------------------------------------------------------------------------------
// Calls

const CONTINENTS = new Set(['EU', 'NA', 'SA', 'AS', 'AF', 'OC', 'AN']);

/** The call without its prefix or suffix (the longer side of the "/"). */
export function coreOf(call: string): string {
  const parts = call.toUpperCase().split('/');
  return parts.reduce((a, b) => (b.length > a.length ? b : a), '');
}

/** A word that is a callsign as CW and RTTY operators send them: letters and digits, a letter before a digit and
 * letters after it ("5NN", "599", "TEST" are not). */
export function isCallWord(w: string): boolean {
  if (w.length < 3 || w.length > 15 || !/^[A-Z0-9/]+$/.test(w)) return false;
  return /^[A-Z0-9]*[A-Z][A-Z0-9]*\d+[A-Z]+$/.test(coreOf(w));
}

/** The same station: the calls equal, or their cores (G4ABC and G4ABC/P). */
export const sameStation = (a: string, b: string): boolean => !!a && !!b && (a.toUpperCase() === b.toUpperCase() || coreOf(a) === coreOf(b));

// ---------------------------------------------------------------------------------------------------------------
// FT messages

/** What an FT message says of its sender: the call and grid, whether it's a CQ (and to whom), and whether it's to
 * `me`. Null with no sender (a hashed call not resolved, free text). */
export function fromFt(message: string, me: string): { call: string; grid: string; cq: boolean; cqTo: string; toMe: boolean } | null {
  const [call, grid] = extractCallsignLocator(message);
  if (!call || call.includes('...')) return null;
  const f = message.trim().toUpperCase().split(/\s+/);
  const cq = isCq(message);
  const cqTo = cq && f.length >= 3 && !isValidCallsign(f[1]!) ? f[1]!.replace(/^CQ_/, '') : '';
  const toMe = !!me && stepsOf(message).some((s) => s.from === call && sameStation(s.to, me));
  return { call, grid, cq, cqTo, toMe };
}

// ---------------------------------------------------------------------------------------------------------------
// CW and RTTY text

const ACTIVITY = new Set(['DX', 'TEST', 'POTA', 'SOTA', 'WWFF', 'IOTA', 'FD', 'NA', 'EU', 'SA', 'AS', 'AF', 'OC', 'AN', 'JA', 'VK', 'ZL', 'W', 'US', 'BOTA', 'LH', 'RTTY', 'CW', 'PSK', 'PSK31', 'QRP']);

/** The CQs in CW or RTTY copy: "CQ [DIRECTION] [DE] CALL CALL", the call sent at least twice within the CQ (one
 * reading of noisy copy is too easily wrong). The caller and the direction ('' none); each call once. */
export function textCqs(text: string): { call: string; to: string }[] {
  const w = text.toUpperCase().split(/[^A-Z0-9/]+/).filter(Boolean);
  const out: { call: string; to: string }[] = [];
  for (let i = 0; i < w.length; i++) {
    if (w[i] !== 'CQ') continue;
    let j = i;
    while (w[j + 1] === 'CQ') j++;
    let to = '';
    if (w[j + 1] && ACTIVITY.has(w[j + 1]!) && !isCallWord(w[j + 1]!)) to = w[++j]!;
    // (the CQ's words: up to the next CQ, or 12 words)
    const end = Math.min(w.length, j + 13);
    const words: string[] = [];
    for (let k = j + 1; k < end && w[k] !== 'CQ'; k++) words.push(w[k]!);
    const counts = new Map<string, number>();
    for (const x of words) if (isCallWord(x)) counts.set(x, (counts.get(x) ?? 0) + 1);
    for (const [call, n] of counts)
      if (n >= 2 && !out.some((o) => o.call === call)) {
        out.push({ call, to });
        break;
      }
    i = j;
  }
  return out;
}

/** Who calls `me` in CW or RTTY copy: "MYCALL [MYCALL] DE CALL". Each caller once. */
export function textToMe(text: string, me: string): string[] {
  if (!me) return [];
  const w = text.toUpperCase().split(/[^A-Z0-9/]+/).filter(Boolean);
  const out: string[] = [];
  for (let i = 0; i < w.length; i++) {
    if (!sameStation(w[i]!, me)) continue;
    let j = i;
    while (w[j + 1] && sameStation(w[j + 1]!, me)) j++;
    if (w[j + 1] === 'DE' && w[j + 2] && isCallWord(w[j + 2]!) && !sameStation(w[j + 2]!, me) && !out.includes(w[j + 2]!)) out.push(w[j + 2]!);
    i = j;
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Speech: my call said

const PHONETIC: Record<string, string> = {
  ALPHA: 'A', ALFA: 'A', BRAVO: 'B', CHARLIE: 'C', DELTA: 'D', ECHO: 'E', FOXTROT: 'F', FOX: 'F', GOLF: 'G', HOTEL: 'H',
  INDIA: 'I', JULIET: 'J', JULIETT: 'J', KILO: 'K', LIMA: 'L', MIKE: 'M', NOVEMBER: 'N', OSCAR: 'O', PAPA: 'P',
  QUEBEC: 'Q', ROMEO: 'R', SIERRA: 'S', TANGO: 'T', UNIFORM: 'U', VICTOR: 'V', WHISKEY: 'W', WHISKY: 'W', XRAY: 'X',
  YANKEE: 'Y', ZULU: 'Z', ZERO: '0', ONE: '1', TWO: '2', THREE: '3', FOUR: '4', FIVE: '5', SIX: '6', SEVEN: '7',
  EIGHT: '8', NINE: '9', NINER: '9',
};

/** Whether a transcript's text has my call said: as written ("M9PSY"), spelled ("M 9 P S Y"), or in phonetics ("Mike
 * Nine Papa Sierra Yankee"), or a mix. The call's core counts (my call without its /P). */
export function saysCall(text: string, me: string): boolean {
  const call = coreOf(me);
  if (call.length < 3) return false;
  const words = text.toUpperCase().replace(/X-RAY/g, 'XRAY').split(/[^A-Z0-9]+/).filter(Boolean);
  // (each word as letters and digits; a word that isn't one breaks the run)
  let run = '';
  for (const x of words) {
    const v = PHONETIC[x] ?? (/^[A-Z0-9]+$/.test(x) && (x.length <= 1 || /\d/.test(x)) ? x : null);
    if (v === null) {
      run = '';
      continue;
    }
    run += v;
    if (run.includes(call)) return true;
    if (run.length > 40) run = run.slice(-20);
  }
  return false;
}

// ---------------------------------------------------------------------------------------------------------------
// The wanted list

export type Trigger = 'cq' | 'heard';
export type HeardMe = 'off' | 'strict' | 'nearby';
export type WhileNeeded = 'always' | 'worked' | 'confirmed';
export const MODE_CHOICES = ['FT8', 'FT4', 'FT2', 'FST4', 'CW', 'RTTY', 'PSK', 'JS8', 'WSPR', 'FST4W', 'SSB'] as const;
/** The beacons, which call nobody. */
const BEACONS = ['WSPR', 'FST4W'];

export interface Wanted {
  id: string;
  /** cty.dat's entity names. */
  entities: string[];
  /** Any entity the logbook still needs (then `entities` is ignored, and "always" counts as "until worked"). */
  any: boolean;
  /** ADIF bands; none: any. */
  bands: string[];
  /** MODE_CHOICES; none: any. */
  modes: string[];
  trigger: Trigger;
  heardMe: HeardMe;
  need: WhileNeeded;
  /** Below this SNR, dB, not counted (null: any). */
  minSnr: number | null;
  /** Directed CQs that leave this station out ("CQ NA" heard in Europe) counted too. */
  directed: boolean;
  on: boolean;
  note: string;
}

export const newWanted = (id: string): Wanted => ({ id, entities: [], any: false, bands: [], modes: [], trigger: 'cq', heardMe: 'off', need: 'worked', minSnr: null, directed: false, on: true, note: '' });

const strs = (v: unknown, max: number, ok: (s: string) => boolean) => (Array.isArray(v) ? [...new Set(v.filter((x): x is string => typeof x === 'string' && ok(x)))].slice(0, max) : []);

/** A saved list made sane: each entry's fields defaulted. */
export function cleanWanted(v: unknown): Wanted[] {
  if (!Array.isArray(v)) return [];
  const out: Wanted[] = [];
  for (const x of v.slice(0, 200)) {
    if (!x || typeof x !== 'object') continue;
    const o = x as Record<string, unknown>;
    const id = typeof o.id === 'string' && o.id ? o.id.slice(0, 40) : `w${out.length}`;
    const w: Wanted = {
      ...newWanted(id),
      entities: strs(o.entities, 400, (s) => s.length > 0 && s.length < 80),
      any: o.any === true,
      bands: strs(o.bands, 30, (s) => /^[0-9.]+c?m$/.test(s)),
      modes: strs(o.modes, MODE_CHOICES.length, (s) => (MODE_CHOICES as readonly string[]).includes(s)),
      trigger: o.trigger === 'heard' ? 'heard' : 'cq',
      heardMe: o.heardMe === 'strict' || o.heardMe === 'nearby' ? o.heardMe : 'off',
      need: o.need === 'always' || o.need === 'confirmed' ? o.need : 'worked',
      minSnr: typeof o.minSnr === 'number' && Number.isFinite(o.minSnr) ? Math.max(-40, Math.min(40, Math.round(o.minSnr))) : null,
      directed: o.directed === true,
      on: o.on !== false,
      note: typeof o.note === 'string' ? o.note.slice(0, 200) : '',
    };
    // (one naming no entity yet is kept, matching nothing: it's being filled in)
    out.push(w);
  }
  return out;
}

/** Where a heard station's slot stands in the logbook: worked (spotWorked's) and confirmed (spotConfirmed's); null
 * unknown (no logbook, or its band or country unknown). */
export interface Slot {
  worked: SpotWorked | null;
  confirmed: SpotWorked | null;
}

/** The evidence that a station hears me: it sent my call; it reported my signal (PSK Reporter); a reporter in its
 * entity did. */
export type HeardEvidence = { kind: 'sent'; ageMs: number } | { kind: 'hears'; snr: number | null; ageMs: number } | { kind: 'nearby'; by: string; snr: number | null; ageMs: number };

export type Level = 'info' | 'warn' | 'alarm';

export interface WantedMatch {
  entry: Wanted;
  level: Level;
  /** What's new: 'dxcc' (not in the log), 'band', 'mode', 'unconfirmed' (worked, not confirmed), '' none. */
  news: 'dxcc' | 'band' | 'mode' | 'unconfirmed' | '';
  evidence: HeardEvidence | null;
}

export interface WantedCtx {
  /** The heard station's entity (null: not known). */
  entity: { name: string; continent: string } | null;
  myContinent: string;
  slot: Slot;
  /** Asked only when an entry wants it. */
  evidence: () => HeardEvidence | null;
}

/** Whether a directed CQ leaves this station out: to another continent, or "DX" from my own. */
export function cqExcludesMe(cqTo: string, theirs: string, mine: string): boolean {
  if (!cqTo || !mine) return false;
  if (cqTo === 'DX') return !!theirs && theirs === mine;
  return CONTINENTS.has(cqTo) && cqTo !== mine;
}

const levelOf = (s: Slot): Level => (s.worked === 'dxcc' ? 'alarm' : s.worked === 'band' || s.worked === 'mode' ? 'warn' : 'info');
const RANK: Record<Level, number> = { info: 0, warn: 1, alarm: 2 };

/** The entry the station matches (the first, in the list's order), or null. */
export function matchWanted(h: Heard, list: readonly Wanted[], ctx: WantedCtx): WantedMatch | null {
  if (h.lowConfidence || !ctx.entity) return null;
  let ev: HeardEvidence | null | undefined;
  for (const e of list) {
    if (!e.on) continue;
    if (!e.any && !e.entities.includes(ctx.entity.name)) continue;
    if (e.bands.length && !e.bands.includes(h.band)) continue;
    if (e.modes.length && !e.modes.includes(/^Q?PSK\d+$/.test(h.mode) ? 'PSK' : h.mode)) continue;
    if (e.trigger === 'cq' && !h.cq) continue;
    if (h.cq && !e.directed && cqExcludesMe(h.cqTo, ctx.entity.continent, ctx.myContinent)) continue;
    if (e.minSnr !== null && h.snr !== null && h.snr < e.minSnr) continue;
    const need = e.any && e.need === 'always' ? 'worked' : e.need;
    // (no logbook to ask: everything is needed)
    if (need === 'worked' && ctx.slot.worked === 'worked') continue;
    if (need === 'confirmed' && ctx.slot.confirmed === 'worked') continue;
    if (e.heardMe !== 'off') {
      if (ev === undefined) ev = ctx.evidence();
      if (!ev || (e.heardMe === 'strict' && ev.kind === 'nearby')) continue;
    }
    const w = ctx.slot.worked;
    const news = w === 'dxcc' || w === 'band' || w === 'mode' ? w : w === 'worked' && ctx.slot.confirmed !== null && ctx.slot.confirmed !== 'worked' ? 'unconfirmed' : '';
    return { entry: e, level: levelOf(ctx.slot), news, evidence: e.heardMe !== 'off' ? (ev ?? null) : null };
  }
  return null;
}

export const higher = (a: Level, b: Level): Level => (RANK[a] >= RANK[b] ? a : b);

export const NEWS_TEXT: Record<WantedMatch['news'], string> = { dxcc: 'new one', band: 'new band', mode: 'new mode', unconfirmed: 'not confirmed yet', '': '' };

/** The evidence in words: "heard you at −15 dB, 4 min ago". */
export function evidenceText(ev: HeardEvidence): string {
  const ago = (ms: number) => (ms < 90_000 ? 'just now' : `${Math.round(ms / 60_000)} min ago`);
  const db = (s: number | null) => (s === null ? '' : ` at ${s > 0 ? '+' : s < 0 ? '−' : ''}${Math.abs(Math.round(s))} dB`);
  if (ev.kind === 'sent') return `sent your call ${ago(ev.ageMs)}`;
  if (ev.kind === 'hears') return `heard you${db(ev.snr)}, ${ago(ev.ageMs)}`;
  return `you were heard nearby by ${ev.by}${db(ev.snr)}, ${ago(ev.ageMs)}`;
}

/** A PSK Reporter spot of my signal, as nearbyOf needs it. */
export interface MySpot {
  rx: string;
  band: string;
  snr: number | null;
  tMs: number;
}

/** A reporter in `entity` that heard me on `band` within `maxAgeMs` (the latest), or null. */
export function nearbyOf(spots: readonly MySpot[], entity: string, band: string, now: number, maxAgeMs: number, entityOf: (call: string) => string | null): HeardEvidence | null {
  let best: MySpot | null = null;
  for (const s of spots) {
    if (s.band !== band || now - s.tMs > maxAgeMs || (best && s.tMs <= best.tMs)) continue;
    if (entityOf(s.rx) === entity) best = s;
  }
  return best ? { kind: 'nearby', by: best.rx, snr: best.snr, ageMs: Math.max(0, now - best.tMs) } : null;
}

// ---------------------------------------------------------------------------------------------------------------
// The watchlist

/** A watchlist's words made sane: capitals, each once; a call, a prefix ending in "*", or a 4- or 6-character grid. */
export function cleanWatch(v: unknown): string[] {
  const words = Array.isArray(v) ? v : typeof v === 'string' ? v.split(/[\s,;]+/) : [];
  const out: string[] = [];
  for (const x of words) {
    if (typeof x !== 'string') continue;
    const w = x.trim().toUpperCase();
    if (!w || out.includes(w)) continue;
    if (isGridWord(w) || /^[A-Z0-9/]{1,10}\*$/.test(w) || isCallWord(w)) out.push(w);
    if (out.length >= 300) break;
  }
  return out;
}

export const isGridWord = (w: string): boolean => /^[A-R]{2}\d{2}([A-X]{2})?$/.test(w);

/** The watchlist word a station matches, or null: its call (or its core), a prefix of its call, its grid square. */
export function watchMatch(h: Pick<Heard, 'call' | 'grid'>, words: readonly string[]): string | null {
  const call = h.call.toUpperCase();
  const grid = h.grid.toUpperCase();
  for (const w of words) {
    if (w.endsWith('*')) {
      const p = w.slice(0, -1);
      if (call.startsWith(p) || coreOf(call).startsWith(p)) return w;
      continue;
    }
    // (a 6-character square is shaped as a call too ("RH91AB"): either)
    if (isGridWord(w) && grid.length >= 4 && grid.startsWith(w.slice(0, Math.min(w.length, grid.length)))) return w;
    if (isCallWord(w) && sameStation(call, w)) return w;
  }
  return null;
}

// ---------------------------------------------------------------------------------------------------------------
// DXpeditions

/** An announced operation, as watching needs it (engine/dxped.ts's Dxped). */
export interface Dx {
  call: string;
  prefixOnly: boolean;
  entity: string;
  startUnix: number;
  endUnix: number;
  operatingCalls?: string[];
}

const DAY_MS = 86_400_000;

/** The operation a station is, while it runs (half a day either side: announcements are loose about time zones), or
 * null. */
export function dxpedOf<D extends Dx>(call: string, list: readonly D[], now: number): D | null {
  for (const d of list) {
    if (d.prefixOnly) continue;
    if (now < d.startUnix * 1000 - DAY_MS / 2 || now > d.endUnix * 1000 + DAY_MS / 2) continue;
    if (sameStation(call, d.call) || (d.operatingCalls ?? []).some((c) => sameStation(call, c))) return d;
  }
  return null;
}

/** Whether today (UTC) is an operation's last day. */
export function lastDay(d: Pick<Dx, 'startUnix' | 'endUnix'>, now: number): boolean {
  const end = d.endUnix * 1000;
  return now >= d.startUnix * 1000 && now <= end && Math.floor(now / DAY_MS) === Math.floor(end / DAY_MS);
}

/** Notifications raised once only (a DXpedition's last day), by "category|coalesce key": when each was raised (ms).
 * Kept with the session, so a reload, another page of it or the history cleared doesn't raise one again. */
export type Raised = Record<string, number>;
const RAISED_KEEP_MS = 2 * DAY_MS;
const RAISED_MAX = 500;

export function cleanRaised(v: unknown): Raised | undefined {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return undefined;
  const out: Raised = {};
  for (const [k, t] of Object.entries(v as Record<string, unknown>).slice(-RAISED_MAX)) if (k && k.length <= 200 && typeof t === 'number' && Number.isFinite(t)) out[k] = t;
  return out;
}

/** One raised at `now`: added, and those raised more than two days before let go (the newest 500 at most). */
export function addRaised(r: Raised, key: string, now: number): Raised {
  const kept = Object.entries(r).filter(([k, t]) => k !== key && now - t <= RAISED_KEEP_MS);
  return Object.fromEntries([...kept.slice(-(RAISED_MAX - 1)), [key, now]]);
}

/** A spot's comment saying the station has gone QRT. */
export const saysQrt = (comment: string): boolean => /\bQRT\b/i.test(comment);

// ---------------------------------------------------------------------------------------------------------------
// Band openings

export interface Opening {
  band: string;
  continent: string;
  /** Stations heard from the continent in the last window. */
  stations: number;
  /** The hour before's, per window (its mean). */
  before: number;
  /** A few of them, strongest first. */
  calls: string[];
}

export interface OpeningsOpts {
  windowMs: number;
  /** The time before the window it's compared with. */
  beforeMs: number;
  /** At least this many stations in the window. */
  min: number;
  /** And this many times the time before's mean per window. */
  factor: number;
  /** One per band and continent in this long. */
  coolMs: number;
  /** A band not listened to for this long starts its hour again. */
  gapMs: number;
}

export const OPENINGS: OpeningsOpts = { windowMs: 10 * 60_000, beforeMs: 60 * 60_000, min: 6, factor: 4, coolMs: 2 * 60 * 60_000, gapMs: 5 * 60_000 };

/** Openings, from the stations decoded here: a band where at least `min` stations from a continent were heard in the
 * last window, `factor` times as many as the hour before's mean (so a band always busy with them never counts), and
 * only on a band listened to for that whole hour and the window (its decode cycles, empty or not). */
export class Openings {
  /** Per band: [continent, call, at, snr]. */
  private heard = new Map<string, { continent: string; call: string; at: number; snr: number }[]>();
  /** Per band: listened to since (the first cycle after a gap), and the last cycle. */
  private listened = new Map<string, { since: number; last: number }>();
  private told = new Map<string, number>();

  constructor(private readonly o: OpeningsOpts = OPENINGS) {}

  /** A decode cycle on a band (with stations or none): it's listened to. */
  cycle(band: string, at: number): void {
    const l = this.listened.get(band);
    if (!l || at - l.last > this.o.gapMs) this.listened.set(band, { since: at, last: at });
    else l.last = Math.max(l.last, at);
  }

  add(band: string, continent: string, call: string, at: number, snr: number): void {
    if (!band || !continent || !call) return;
    let l = this.heard.get(band);
    if (!l) this.heard.set(band, (l = []));
    l.push({ continent, call, at, snr });
  }

  /** The openings now (each said once in `coolMs`). */
  check(now: number): Opening[] {
    const o = this.o;
    const out: Opening[] = [];
    for (const [band, list] of this.heard) {
      const from = now - o.windowMs - o.beforeMs;
      while (list.length && list[0]!.at < from) list.shift();
      const l = this.listened.get(band);
      if (!l || now - l.last > o.gapMs || l.since > from) continue;
      const by = new Map<string, { now: Map<string, number>; before: Set<string> }>();
      for (const x of list) {
        let c = by.get(x.continent);
        if (!c) by.set(x.continent, (c = { now: new Map(), before: new Set() }));
        if (x.at >= now - o.windowMs) c.now.set(x.call, Math.max(c.now.get(x.call) ?? -99, x.snr));
        else c.before.add(x.call);
      }
      for (const [continent, c] of by) {
        const before = c.before.size / (o.beforeMs / o.windowMs);
        const key = `${band}|${continent}`;
        if (c.now.size < o.min || c.now.size < o.factor * Math.max(before, 1)) continue;
        if (now - (this.told.get(key) ?? -Infinity) < o.coolMs) continue;
        this.told.set(key, now);
        const calls = [...c.now].sort((a, b) => b[1] - a[1]).map(([call]) => call);
        out.push({ band, continent, stations: c.now.size, before: Math.round(before * 10) / 10, calls: calls.slice(0, 4) });
      }
    }
    return out;
  }
}

export const CONTINENT_NAME: Record<string, string> = { EU: 'Europe', NA: 'North America', SA: 'South America', AS: 'Asia', AF: 'Africa', OC: 'Oceania', AN: 'Antarctica' };

// ---------------------------------------------------------------------------------------------------------------
// New confirmations

/** What's read of the logbook's index (engine/logfields.ts's Index). */
export interface ConfIndex {
  id: number[];
  book: number[];
  call: string[];
  band: string[];
  mode: string[];
  conf?: number[];
}

export interface Confirmation {
  call: string;
  band: string;
  mode: string;
  entity: string;
  /** The slot it fills: the entity's first confirmed, the band's, the mode group's on the band; '' one already was. */
  news: 'dxcc' | 'band' | 'mode' | '';
}

/** QSOs of a book confirmed since the index before (in both, unconfirmed then): each with the slot it fills, against
 * what was confirmed before them (in the order they came). And how many entities are confirmed now. */
export function newConfirmations(before: ConfIndex, after: ConfIndex, book: number, entityOf: (call: string) => string | null, groupOf: (mode: string) => string): { list: Confirmation[]; entities: number } {
  const was = new Map<number, number>();
  // (an index without the column, from an older server: nothing in it is taken as newly confirmed after)
  for (let i = 0; i < before.id.length; i++) was.set(before.id[i]!, before.conf ? (before.conf[i] ?? 0) : 1);
  const slots = new Map<string, Map<string, Set<string>>>();
  const put = (e: string, band: string, g: string) => {
    let b = slots.get(e);
    if (!b) slots.set(e, (b = new Map()));
    let s = b.get(band);
    if (!s) b.set(band, (s = new Set()));
    s.add(g);
  };
  const fresh: number[] = [];
  for (let i = 0; i < after.id.length; i++) {
    if (after.book[i] !== book || !after.conf?.[i]) continue;
    const e = entityOf((after.call[i] ?? '').toUpperCase());
    const prev = was.get(after.id[i]!);
    if (prev === 0) fresh.push(i);
    else if (e) put(e, after.band[i] ?? '', groupOf(after.mode[i] ?? ''));
  }
  const list: Confirmation[] = [];
  for (const i of fresh) {
    const call = after.call[i] ?? '';
    const band = after.band[i] ?? '';
    const mode = after.mode[i] ?? '';
    const e = entityOf(call.toUpperCase());
    if (!e) {
      list.push({ call, band, mode, entity: '', news: '' });
      continue;
    }
    const g = groupOf(mode);
    const b = slots.get(e);
    const news = !b ? 'dxcc' : !band ? '' : !b.get(band) ? 'band' : !b.get(band)!.has(g) ? 'mode' : '';
    list.push({ call, band, mode, entity: e, news });
    put(e, band, g);
  }
  return { list, entities: slots.size };
}

/** New confirmations as a notification (null: none fill a slot). */
export function confirmationNote(c: { list: Confirmation[]; entities: number }): { level: Level; title: string; body: string } | null {
  const needed = c.list.filter((x) => x.news);
  if (!needed.length) return null;
  const dxcc = needed.filter((x) => x.news === 'dxcc');
  const what = (x: Confirmation) => `${x.call} (${x.entity}, ${x.band} ${x.mode})`;
  if (needed.length === 1) {
    const x = needed[0]!;
    return {
      level: x.news === 'dxcc' ? 'alarm' : 'warn',
      title: x.news === 'dxcc' ? `${x.call} confirmed: ${x.entity}, DXCC ${c.entities}` : `${x.call} confirmed: ${x.entity} on ${x.band}${x.news === 'mode' ? ` ${x.mode}` : ''}`,
      body: `${x.band} ${x.mode} · ${x.news === 'dxcc' ? 'a new entity confirmed' : x.news === 'band' ? 'a new band slot confirmed' : 'a new mode slot confirmed'}${c.list.length > 1 ? ` · ${c.list.length} confirmations in all` : ''}`,
    };
  }
  const counts = [dxcc.length && `${dxcc.length} new ${dxcc.length === 1 ? 'entity' : 'entities'}`, needed.filter((x) => x.news === 'band').length && `${needed.filter((x) => x.news === 'band').length} band slots`, needed.filter((x) => x.news === 'mode').length && `${needed.filter((x) => x.news === 'mode').length} mode slots`].filter(Boolean);
  const shown = [...dxcc, ...needed.filter((x) => x.news !== 'dxcc')].slice(0, 4).map(what);
  return {
    level: dxcc.length ? 'alarm' : 'warn',
    title: `${needed.length} needed confirmations: ${counts.join(', ')}`,
    body: `${shown.join(' · ')}${needed.length > 4 ? ` and ${needed.length - 4} more` : ''} · DXCC ${c.entities} confirmed`,
  };
}

// ---------------------------------------------------------------------------------------------------------------
// What's watched for (kept with the session's settings)

export interface WatchCfg {
  wanted: Wanted[];
  /** Cluster, RBN and POTA spots count for the wanted list too (not only what's decoded here). */
  wantedSpots: boolean;
  /** The watchlist: calls, prefixes ("VK9*"), grid squares. */
  words: string[];
  /** Spots count for the watchlist too. */
  wordSpots: boolean;
}

export const DEFAULT_WATCH: WatchCfg = { wanted: [], wantedSpots: false, words: [], wordSpots: true };

export function cleanWatchCfg(v: unknown): WatchCfg {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
  return { wanted: cleanWanted(o.wanted), wantedSpots: o.wantedSpots === true, words: cleanWatch(o.words), wordSpots: o.wordSpots !== false };
}

/** What hears now: the modes decoded here (the skimmer's, the decoder windows': FT8, FT4, FST4, WSPR, FST4W, CW, RTTY, PSK), and whether a
 * spot source (cluster, RBN, POTA) is on. */
export interface Running {
  modes: ReadonlySet<string>;
  spots: boolean;
}

const orList = (xs: readonly string[]) => (xs.length <= 1 ? (xs[0] ?? '') : `${xs.slice(0, -1).join(', ')} or ${xs[xs.length - 1]}`);

/** Why nothing running could match an entry now (null: something can). */
export function coverage(w: Pick<Wanted, 'modes' | 'trigger' | 'on'>, run: Running, wantedSpots: boolean): string | null {
  if (!w.on) return null;
  if (w.trigger === 'cq' && w.modes.length && w.modes.every((m) => BEACONS.includes(m))) return `${orList(w.modes)} stations don't call CQ: set it to “heard at all”`;
  if (wantedSpots && run.spots) return null;
  const want = w.modes.length ? w.modes.filter((m) => !(w.trigger === 'cq' && BEACONS.includes(m))) : [...MODE_CHOICES];
  if (want.some((m) => run.modes.has(m))) return null;
  if (want.length === 1 && want[0] === 'SSB') return wantedSpots ? 'SSB is heard only in spots: switch a spot source on (cluster, RBN, POTA)' : 'SSB is heard only in spots: let spots count, below';
  const decodable = want.filter((m) => m !== 'SSB');
  return `Nothing running hears ${w.modes.length ? orList(decodable) : 'anything'} now: start the skimmer${decodable.some((m) => m === 'CW' || m === 'RTTY' || m === 'PSK' || m === 'JS8') ? ' or a decoder' : ' or an FT decoder'}${wantedSpots ? '' : ', or let spots count'}`;
}
