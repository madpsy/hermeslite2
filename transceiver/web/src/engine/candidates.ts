// Candidates: stations I hear that can hear me, so a QSO with them is likely to go through. What PSK Reporter says
// of my signal (engine/hearing.ts) set against what my FT decoders hear, band and mode alike:
//   hears    it reported me on this band and mode in the last HEARS_MS (its report of me, and when);
//   not      it reports to PSK Reporter (its own record there) and I sent MIN_OVERS or more on this band and mode
//            in the time its spots of me would have come by now, and none came: it likely doesn't hear me;
//   unknown  anything else (most stations don't report: no evidence either way).
// Spots come minutes late, so "hears" is a strong hint, not a promise, and "not" only counts overs old enough for
// their spots to have come.
//
// The hunt (ftqso.ts: nobody calling me, the best CQ heard answered) ranks by these, limited by the operator's
// countries and continents and the logbook (anyone not worked on the band, or only what's new there); the candidates
// window lists them for a double-click.

import * as H from './hearing';
import * as cty from './cty';
import * as grids from './grids';
import * as LB from './logbook';
import * as P from './prefs';
import * as W from './worked';
import { placePasses } from './ftfilter';
import { baseCallsign } from './ftseq';
import { create } from 'zustand';

/** A spot of me this recent counts. */
export const HEARS_MS = 20 * 60_000;
/** A spot comes this late at most (a receiver uploads every few minutes): an over younger isn't evidence yet. */
export const SPOT_LAG_MS = 6 * 60_000;
/** Overs of mine on the band and mode, old enough, that a reporter missing them all means it likely can't hear me. */
export const MIN_OVERS = 3;

export type Evidence = { kind: 'hears'; snr: number | null; ageMs: number } | { kind: 'not'; overs: number } | { kind: 'unknown' };

const UNKNOWN: Evidence = { kind: 'unknown' };

/** Each receiver's newest spot of me, by "BASE|band|mode" (the spots' own array: built once a version). */
const indexes = new WeakMap<readonly H.Spot[], Map<string, H.Spot>>();
export function spotIndex(spots: readonly H.Spot[]): Map<string, H.Spot> {
  let m = indexes.get(spots);
  if (m) return m;
  m = new Map();
  for (const s of spots) {
    const k = `${baseCallsign(s.rx)}|${s.band}|${s.mode}`;
    const was = m.get(k);
    if (!was || s.tMs >= was.tMs) m.set(k, s);
  }
  indexes.set(spots, m);
  return m;
}

/** What's known of whether `call` hears me (pure: tests). `reporter`: it has a record at PSK Reporter (undefined: not
 *  known yet); `overs`: my overs' slots on this band and mode. */
export function evidenceOf(call: string, band: string, mode: string, now: number, spots: readonly H.Spot[], reporter: boolean | undefined, overs: readonly number[]): Evidence {
  if (!call || !band) return UNKNOWN;
  const s = spotIndex(spots).get(`${baseCallsign(call)}|${band}|${mode}`);
  if (s && now - s.tMs <= HEARS_MS) return { kind: 'hears', snr: s.snr, ageMs: Math.max(0, now - s.tMs) };
  if (reporter) {
    const n = overs.filter((t) => t >= now - HEARS_MS && t <= now - SPOT_LAG_MS).length;
    if (n >= MIN_OVERS) return { kind: 'not', overs: n };
  }
  return UNKNOWN;
}

export type HuntBy = 'signal' | 'hears' | 'only';
export type HuntNeed = 'any' | 'new' | 'dxcc';

/** A CQ's worth to the hunt (higher first), or null: not answered. `mySnr`: how I hear it; `pile`: stations seen
 *  calling it. By signal: as before (my report of it, less 4 dB a caller). Hearing me first: every one that does
 *  (by the weaker way of the path) before any not known; one that likely doesn't, never. Only those hearing me: the
 *  rest never. */
export const HEARS_FIRST = 1000;
/** The hunt's first sort, before the operator's priority: with 'hears me first', a station that hears me (0) before
 *  one that doesn't say (1), so a new country that may not hear me never comes before one that does. */
export const huntGroup = (ev: Evidence, by: HuntBy): number => (by === 'hears' && ev.kind !== 'hears' ? 1 : 0);
export function huntScore(mySnr: number, ev: Evidence, pile: number, by: HuntBy): number | null {
  const crowd = 4 * pile;
  if (by === 'signal') return mySnr - crowd;
  if (ev.kind === 'hears') return HEARS_FIRST + Math.min(mySnr, ev.snr ?? mySnr) - crowd;
  if (by === 'only' || ev.kind === 'not') return null;
  return mySnr - crowd;
}

/** The operator's countries and continents for the hunt ('|' between names; none: everywhere). */
export function placesOf(countries: string, continents: string): { countries: string[]; continents: string[] } {
  const list = (s: string) => s.split('|').map((x) => x.trim()).filter(Boolean);
  return { countries: list(countries), continents: list(continents) };
}
export const joinPlaces = (v: string[]) => v.join('|');

/** What's new about a station on the band, to the logbook: its continent, its country, its square (a new continent
 *  is a new country too). */
export type New = 'cont' | 'dxcc' | 'grid';
export const NEW_TEXT: Record<New, string> = { cont: 'new continent', dxcc: 'new country', grid: 'new square' };
export function newsOf(call: string, grid: string, w: W.Worked | null): Set<New> {
  const out = new Set<New>();
  if (!w) return out;
  const e = cty.lookup(call);
  if (e && e.continent && !w.continents.has(e.continent)) out.add('cont');
  if (e && !w.countries.has(e.name)) out.add('dxcc');
  const g = W.grid4(grid || grids.gridOf(call));
  if (g && !w.grids.has(g)) out.add('grid');
  return out;
}
/** The newest thing about it: a continent, else a country, else a square (null: nothing new). */
export function needOf(call: string, grid: string, w: W.Worked | null): New | null {
  const n = newsOf(call, grid, w);
  return n.has('cont') ? 'cont' : n.has('dxcc') ? 'dxcc' : n.has('grid') ? 'grid' : null;
}
export function needPasses(need: New | null, want: HuntNeed): boolean {
  return want === 'any' || (want === 'dxcc' ? need === 'cont' || need === 'dxcc' : need !== null);
}

/** The operator's priority, most wanted first ('cont,dxcc,grid'): parsed, unknown and repeated names dropped. */
export function priorityOf(s: string): New[] {
  const out: New[] = [];
  for (const x of s.split(',').map((x) => x.trim())) if ((x === 'cont' || x === 'dxcc' || x === 'grid') && !out.includes(x)) out.push(x);
  return out;
}
/** A station's place in the priority: the first of its news the list has (lower first); the list's length for none. */
export function tierOf(news: ReadonlySet<New>, priority: readonly New[]): number {
  for (const [i, p] of priority.entries()) if (news.has(p)) return i;
  return priority.length;
}

// ---------------------------------------------------------------------------------------------------------------
// The page's: my overs, PSK Reporter's records, the logbook.

/** My overs on the air: band, mode, slot. Kept with the session's state (a page loaded again still knows them). */
const OVERS_KEY = 'hl2trx.ftOvers';
let overs: { band: string; mode: string; ms: number }[] | null = null;
function oversNow(): { band: string; mode: string; ms: number }[] {
  if (overs) return overs;
  try {
    const o = JSON.parse((typeof localStorage === 'undefined' ? null : localStorage.getItem(OVERS_KEY)) ?? '[]') as unknown;
    overs = Array.isArray(o) ? o.filter((x): x is { band: string; mode: string; ms: number } => !!x && typeof x.band === 'string' && typeof x.mode === 'string' && typeof x.ms === 'number') : [];
  } catch {
    overs = [];
  }
  return overs;
}
export function sentOver(band: string, mode: string, slotMs: number): void {
  if (!band) return;
  overs = [...oversNow().filter((o) => o.ms >= slotMs - 2 * HEARS_MS && !(o.ms === slotMs && o.band === band && o.mode === mode)), { band, mode, ms: slotMs }];
  try {
    if (typeof localStorage !== 'undefined') localStorage.setItem(OVERS_KEY, JSON.stringify(overs));
  } catch {
    // (refused: kept for this page)
  }
}
export const oversOn = (band: string, mode: string) => oversNow().filter((o) => o.band === band && o.mode === mode).map((o) => o.ms);

/** Whether `call` reports to PSK Reporter (its record there): undefined until known. */
export function reporterIn(call: string, info: ReadonlyMap<string, unknown>): boolean | undefined {
  const base = baseCallsign(call);
  if (info.has(base)) return info.get(base) !== null;
  return H.askedLongAgo(base) ? false : undefined;
}
/** As reporterIn, asked about if not yet. */
export function reporter(call: string): boolean | undefined {
  const r = reporterIn(call, H.useHearing.getState().info);
  if (r === undefined) H.askAbout([baseCallsign(call)]);
  return r;
}

/** What's known now of whether `call` hears me on `band` in `mode` ("FT8"). */
export function evidence(call: string, band: string, mode: string, now: number): Evidence {
  const st = H.useHearing.getState();
  if (st.status === 'off' && !st.spots.length) return UNKNOWN;
  return evidenceOf(call, band, mode, now, st.spots, reporter(call), oversOn(band, mode));
}

/** The logbook's worked on a band (the Worked map's: its modes counted), kept until the logbook changes. */
let workedKey = '';
let workedVal: W.Worked | null = null;
const placeForWorked: W.PlaceOf = (call) => {
  const e = cty.lookup(call);
  return e ? { name: e.name, continent: e.continent, iso2: e.iso2 } : null;
};
export function workedOn(band: string): W.Worked | null {
  const s = LB.useLog.getState();
  const b = LB.activeBook(s);
  if (!b || !band) return null;
  const modes = P.get('ftWorkedModes');
  const k = `${b.id}|${band}|${modes}|${s.version}|${s.lookup.idx.id.length}`;
  if (k !== workedKey) {
    workedKey = k;
    workedVal = W.workedOn(s.lookup.idx, b.id, band, modes, placeForWorked, grids.gridOf);
  }
  return workedVal;
}

/** A station passes the operator's places for the hunt. */
export function placeOk(call: string, countries: string, continents: string): boolean {
  return placePasses(placesOf(countries, continents), cty.lookup(call));
}

// ---------------------------------------------------------------------------------------------------------------
// Odd and even. Sending in one cycle, I hear only the other: stations sending in mine I can't decode, and they can't
// hear me (they're sending as I am). The run moves to the other cycle (ftqso.ts, nothing going on: CQ, nobody
// calling, between QSOs, never during one), to listen to the half it couldn't hear and be heard by it:
//   every  after `flipAfter` overs of mine on a cycle;
//   smart  after `flipAfter` CQs in a row unanswered (to look), or, at least `flipStay` overs on, sooner when the
//          stations heard in my own cycle (before I moved to it, the last FLIP_SEEN_MS) are worth clearly more than
//          those I hear now: each counted by what's known of it hearing me (hears 3, unknown 1, not 0), more for a
//          CQ, none if worked here, given up on, or not wanted.

export type Flip = 'off' | 'smart' | 'every';
/** A station seen in a cycle this lately counts for it. */
export const FLIP_SEEN_MS = 10 * 60_000;

/** A station last heard in a cycle (0: even, the first; 1: odd), and whether calling CQ. */
export interface Seen {
  parity: 0 | 1;
  ms: number;
  cq: boolean;
}

/** A cycle's worth: its stations heard lately, each by `worth` (0: not worth calling). */
export function sideScore(seen: ReadonlyMap<string, Seen>, parity: 0 | 1, now: number, worth: (call: string) => number): number {
  let n = 0;
  for (const [call, s] of seen) if (s.parity === parity && now - s.ms <= FLIP_SEEN_MS) n += worth(call) * (s.cq ? 1.5 : 1);
  return n;
}

/** A station's worth to the flip: by what's known of it hearing me. */
export const worthOf = (ev: Evidence): number => (ev.kind === 'hears' ? 3 : ev.kind === 'not' ? 0 : 1);

/** Whether to move to the other cycle now, and why (null: stay). `overs`: mine on this cycle since moving to it;
 *  `unanswered`: my CQs on it in a row, nobody calling; `listening`/`mine`: the cycles' worth (the one I hear now, the
 *  one I send in). */
export function flipWhy(o: { flip: Flip; after: number; stay: number; overs: number; unanswered: number; listening: number; mine: number }): 'every' | 'quiet' | 'better' | null {
  if (o.flip === 'off') return null;
  if (o.flip === 'every') return o.overs >= o.after ? 'every' : null;
  if (o.unanswered >= o.after) return 'quiet';
  if (o.overs >= o.stay && o.mine >= 2 && o.mine > 1.5 * o.listening) return 'better';
  return null;
}

// ---------------------------------------------------------------------------------------------------------------
// The candidates list (the decoder window's): each station heard lately, by its latest message.

/** What a station is doing, as its latest message says: calling me, calling CQ, just finished a QSO (its RR73 or
 *  73: free next), or in a QSO with another. */
export type Doing = 'me' | 'cq' | 'free' | 'busy';
const DOING_RANK: Record<Doing, number> = { me: 0, cq: 1, free: 2, busy: 3 };
const EV_RANK = { hears: 0, unknown: 1, not: 2 } as const;

/** Heard this lately: listed. */
export const LIST_MS = 2 * 60_000;

export interface Cand<D> {
  call: string;
  d: D;
  doing: Doing;
  ev: Evidence;
}

const isCall = (c: string) => /^[A-Z0-9/]{3,}$/.test(c) && /\d/.test(c);

/** A message's sender and what it's doing (null: not a station's standard message). */
export function doingOf(message: string, me: readonly string[]): { call: string; doing: Doing } | null {
  const w = message.trim().toUpperCase().replace(/[<>]/g, '').split(/\s+/);
  if (w[0] === 'CQ') {
    const i = w.length >= 3 && /^(DX|[A-Z]{2}|\d{3})$/.test(w[1]!) && isCall(w[2]!) ? 2 : 1;
    return w[i] && isCall(w[i]!) ? { call: w[i]!, doing: 'cq' } : null;
  }
  if (w.length < 2 || !isCall(w[1]!) || me.includes(w[1]!)) return null;
  if (me.includes(w[0]!)) return { call: w[1]!, doing: 'me' };
  return { call: w[1]!, doing: w.length === 3 && /^(RR73|73)$/.test(w[2]!) ? 'free' : 'busy' };
}

/** The stations heard since `sinceMs` (`decodes` oldest first), each by its latest message, ranked: calling me,
 *  CQ, free, busy; then the priority's `tier`, and hearing me, not known, not (`hearsFirst`, the hunt's 'hears me
 *  first': hearing me before the tier, as the hunt has it); then the weaker way of the path (my report of them,
 *  theirs of me). `skip`: not listed (worked, mine...). */
export function candidatesOf<D extends { periodMs: number; message: string; snr: number }>(decodes: readonly D[], sinceMs: number, me: readonly string[], evidenceFor: (call: string) => Evidence, skip: (call: string) => boolean, tier: (call: string, message: string) => number = () => 0, hearsFirst = false): Cand<D>[] {
  const latest = new Map<string, Cand<D>>();
  for (const d of decodes) {
    if (d.periodMs < sinceMs) continue;
    const x = doingOf(d.message, me);
    if (!x) continue;
    const base = baseCallsign(x.call);
    if (me.includes(base)) continue;
    latest.set(base, { call: x.call, d, doing: x.doing, ev: UNKNOWN });
  }
  const out: (Cand<D> & { tier: number })[] = [];
  for (const c of latest.values()) {
    if (skip(c.call)) continue;
    out.push({ ...c, ev: evidenceFor(c.call), tier: tier(c.call, c.d.message) });
  }
  const weaker = (c: Cand<D>) => Math.min(c.d.snr, c.ev.kind === 'hears' && c.ev.snr !== null ? c.ev.snr : c.d.snr);
  return out
    .sort((a, b) => DOING_RANK[a.doing] - DOING_RANK[b.doing] || (hearsFirst ? EV_RANK[a.ev.kind] - EV_RANK[b.ev.kind] || a.tier - b.tier : a.tier - b.tier || EV_RANK[a.ev.kind] - EV_RANK[b.ev.kind]) || weaker(b) - weaker(a))
    .map(({ tier: _t, ...c }) => c);
}

/** Ready to call now: calling CQ or just finished, hearing me. */
export const ready = (c: Cand<unknown>) => (c.doing === 'cq' || c.doing === 'free' || c.doing === 'me') && c.ev.kind === 'hears';

// ---------------------------------------------------------------------------------------------------------------
// Stations that hear me (PSK Reporter says) and still don't answer: each time the hunt gives up on one counted, and
// at `ignoreAfter` it's ignored: never hunted, nor queued (one calling me is still answered: it does hear me). Kept
// in localStorage, the counts a week; the operator takes stations off the list (one, several, all); a QSO with one
// takes it off too.


const IGN_KEY = 'hl2trx.ftIgnore';
const COUNT_MS = 7 * 24 * 3600_000;

export interface Ignored {
  /** When it went on the list, and the band it was on then. */
  at: number;
  band: string;
  /** The attempts it took. */
  n: number;
}
interface IgnStore {
  /** Base call → its failed attempts' times (it hearing me each time). */
  tries: Record<string, number[]>;
  ignored: Record<string, Ignored>;
}

function loadIgn(): IgnStore {
  try {
    const o = JSON.parse(localStorage.getItem(IGN_KEY) ?? 'null') as Partial<IgnStore> | null;
    if (o && typeof o === 'object') return { tries: o.tries ?? {}, ignored: o.ignored ?? {} };
  } catch {
    // (unreadable: forgotten)
  }
  return { tries: {}, ignored: {} };
}

export const useIgnore = create<IgnStore>(() => (typeof localStorage === 'undefined' ? { tries: {}, ignored: {} } : loadIgn()));

function saveIgn(): void {
  try {
    localStorage.setItem(IGN_KEY, JSON.stringify(useIgnore.getState()));
  } catch {
    // (full or refused: kept for this page)
  }
}

/** What's kept read again from the session's state (the ignore list, my overs). */
export function reload(): void {
  overs = null;
  useIgnore.setState(loadIgn());
}

export const isIgnored = (call: string): boolean => baseCallsign(call) in useIgnore.getState().ignored;

/** Entries on the list longer than `forMs` (0: kept until taken off) taken off. */
export function expireIgnored(forMs: number, now = Date.now()): void {
  if (forMs <= 0) return;
  const st = useIgnore.getState();
  const gone = Object.entries(st.ignored).filter(([, v]) => now - v.at >= forMs).map(([k]) => k);
  if (gone.length) unignore(gone);
}

/** The hunt gave up on `call`, which PSK Reporter says hears me: counted; `after` of them (0: never) within
 *  `withinMs` (hours apart, or minutes) and it's ignored. True when it went on the list now. */
export function attemptFailed(call: string, band: string, after: number, withinMs: number, now = Date.now()): boolean {
  const base = baseCallsign(call);
  const st = useIgnore.getState();
  const tries = [...(st.tries[base] ?? []).filter((t) => t >= now - COUNT_MS), now];
  const go = after > 0 && tries.filter((t) => t >= now - withinMs).length >= after && !(base in st.ignored);
  useIgnore.setState({
    tries: { ...st.tries, [base]: go ? [] : tries },
    ignored: go ? { ...st.ignored, [base]: { at: now, band, n: tries.length } } : st.ignored,
  });
  saveIgn();
  return go;
}

/** Taken off the list (and its count cleared): these calls, or every one. */
export function unignore(calls: string[] | 'all'): void {
  const st = useIgnore.getState();
  if (calls === 'all') useIgnore.setState({ ignored: {}, tries: {} });
  else {
    const ignored = { ...st.ignored };
    const tries = { ...st.tries };
    for (const c of calls) {
      delete ignored[baseCallsign(c)];
      delete tries[baseCallsign(c)];
    }
    useIgnore.setState({ ignored, tries });
  }
  saveIgn();
}

/** A QSO with `call`: it answers after all. */
export function worked(call: string): void {
  const base = baseCallsign(call);
  const st = useIgnore.getState();
  if (base in st.ignored || base in st.tries) unignore([base]);
}
