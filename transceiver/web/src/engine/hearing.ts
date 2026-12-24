// Who hears me: PSK Reporter's spots of my call (server/hearing.rs: its own connection to mqtt.pskreporter.info for
// this page, while the FT QSO window is open; and first the hours before, from PSK Reporter's query API). Kept here for
// the page's visit; the window's Hearing map picks the band, the modes and the time.
//
// Spots come late: a receiver sends PSK Reporter what it heard every few minutes, so the last minutes fill in as they
// come (the map's time is ten minutes at least).

import { create } from 'zustand';
import * as LF from './logfields';
import type { WorkedModes } from './worked';

export interface Spot {
  /** The receiver. */
  rx: string;
  rxGrid: string;
  hz: number;
  band: string;
  mode: string;
  /** dB; null when the receiver gave none. */
  snr: number | null;
  /** When I sent it (the start of the transmission, where known), ms. */
  tMs: number;
  /** The receiver's country (ADIF number), when the feed gave it. */
  dxcc?: number;
  /** When it came here, ms (the hours before: 0). */
  gotMs: number;
}

/** A receiver's own record (pskr/rxinfo). */
export interface RxInfo {
  rig: string;
  antenna: string;
  decoder: string;
  grid: string;
}

export type Status = 'off' | 'connecting' | 'live' | 'retrying';

interface State {
  call: string;
  status: Status;
  error: string;
  /** Until when a retry waits (ms), while retrying. */
  retryAt: number;
  spots: Spot[];
  /** Receivers' records: null, none (or gone). */
  info: Map<string, RxInfo | null>;
  /** How far back the hours before reached (ms; 0 until they came), and whether they came. */
  backFrom: number;
  back: 'waiting' | 'done' | 'failed';
  backError: string;
  /** When this call was first followed (ms): what's had starts here, or at backFrom. */
  startedMs: number;
}

const EMPTY = (): State => ({
  call: '',
  status: 'off',
  error: '',
  retryAt: 0,
  spots: [],
  info: new Map(),
  backFrom: 0,
  back: 'waiting',
  backError: '',
  startedMs: 0,
});
export const useHearing = create<State>(EMPTY);

/** How far back the query API is asked (server/hearing.rs BACK_S). */
export const BACK_MS = 6 * 3600_000;
/** Spots kept at most, and for how long. */
const KEEP = 200_000;
const KEEP_MS = 7 * 86_400_000;

const key = (s: Pick<Spot, 'rx' | 'tMs' | 'mode' | 'hz'>) => `${s.rx}|${s.mode}|${Math.round(s.tMs / 1000)}|${Math.round(s.hz / 10)}`;

/** A spot from the feed's fields (the live feed's, or the query API's in them); null for one that won't do. */
export function spotOf(o: Record<string, unknown>, gotMs: number): Spot | null {
  const rx = typeof o.rc === 'string' ? o.rc.toUpperCase() : '';
  const hz = Number(o.f);
  const t = Number(o.t_tx ?? o.t);
  // (a receiver named, not a callsign: the query API passes them on, the live feed doesn't)
  if (!/^[A-Z0-9/]{3,15}$/.test(rx) || !/\d/.test(rx) || !Number.isFinite(hz) || hz <= 0 || !Number.isFinite(t) || t <= 0) return null;
  const snr = typeof o.rp === 'number' && Number.isFinite(o.rp) ? o.rp : null;
  return {
    rx,
    rxGrid: typeof o.rl === 'string' ? o.rl : '',
    hz,
    band: LF.bandOf(hz),
    mode: typeof o.md === 'string' ? o.md.toUpperCase() : '',
    snr,
    tMs: t * 1000,
    ...(typeof o.ra === 'number' ? { dxcc: o.ra } : {}),
    gotMs,
  };
}

/** The store after a message from the server (pure: tests). `seen` holds the spots' keys. */
export function apply(s: State, m: Record<string, unknown>, now: number, seen: Set<string>): Partial<State> | null {
  switch (m.k) {
    case 'state': {
      const st = m.state === 'live' || m.state === 'retrying' || m.state === 'connecting' ? m.state : 'connecting';
      return {
        status: st,
        error: typeof m.error === 'string' ? m.error : '',
        retryAt: st === 'retrying' ? now + Number(m.in ?? 0) * 1000 : 0,
      };
    }
    case 'spot': {
      const sp = spotOf((m.s ?? {}) as Record<string, unknown>, now);
      if (!sp || seen.has(key(sp))) return null;
      seen.add(key(sp));
      return { spots: [...s.spots, sp] };
    }
    case 'back': {
      const add: Spot[] = [];
      for (const o of Array.isArray(m.spots) ? m.spots : []) {
        const sp = spotOf(o as Record<string, unknown>, 0);
        if (sp && !seen.has(key(sp))) {
          seen.add(key(sp));
          add.push(sp);
        }
      }
      const err = typeof m.error === 'string' ? m.error : '';
      return {
        spots: [...add, ...s.spots].sort((a, b) => a.tMs - b.tMs),
        back: err ? 'failed' : 'done',
        backError: err,
        backFrom: err ? 0 : now - BACK_MS,
      };
    }
    case 'rx': {
      if (typeof m.call !== 'string') return null;
      const o = m.info as Record<string, unknown> | null;
      const str = (v: unknown) => (typeof v === 'string' ? v.trim() : '');
      const info = new Map(s.info);
      info.set(
        m.call.toUpperCase(),
        o && typeof o === 'object'
          ? {
              rig: str(o.rig),
              antenna: str(o.antenna),
              decoder: str(o.decoder),
              grid: str(o.grid),
            }
          : null,
      );
      return { info };
    }
  }
  return null;
}

// ---------------------------------------------------------------------------------------------------------------
// The connection: one, for the call followed, while anything follows it.

/** Reconnecting to this server: the first wait, and the longest (ms). */
export const RETRY_FIRST = 5000;
export const RETRY_MAX = 60_000;

/** The wait after the one given: doubled, to a minute at most (the server's feed backs off the same way). */
export const nextWait = (ms: number): number => Math.min(ms * 2, RETRY_MAX);

/** The pause before trying again: the wait and up to a quarter more (`r` in [0, 1): pages that lost the server
 *  together don't all come back at once), never past a minute. */
export const pauseFor = (ms: number, r: number): number => Math.min(Math.round(ms * (1 + r / 4)), RETRY_MAX);

let ws: WebSocket | null = null;
let followers = 0;
let retry = 0;
/** The wait before the next try: reset once a connection opens. */
let wait = RETRY_FIRST;
let flush = 0;
let seen = new Set<string>();
/** Receivers asked about (their records), and those to ask. */
let asked = new Set<string>();
let toAsk = new Set<string>();
/** When each was asked (its record, if it has one, comes back within a second or two). */
let askedAt = new Map<string, number>();
let pending: Record<string, unknown>[] = [];
let drain = 0;

function open(call: string): void {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const w = new WebSocket(`${proto}//${location.host}/ws/hearing?call=${encodeURIComponent(call)}`);
  ws = w;
  useHearing.setState({ status: 'connecting', error: '' });
  w.onopen = () => {
    wait = RETRY_FIRST;
    // (a new connection on the server: every receiver asked about again)
    toAsk = new Set([...asked, ...toAsk]);
    asked = new Set();
    askedAt = new Map();
  };
  w.onmessage = (e) => {
    try {
      pending.push(JSON.parse(String(e.data)) as Record<string, unknown>);
    } catch {
      return;
    }
    // (taken in at most every half second: the hours before come at once, the live ones in bursts)
    drain ||= window.setTimeout(take, 500);
  };
  w.onclose = () => {
    if (ws !== w) return;
    ws = null;
    // (never given up while anything follows the call)
    if (followers > 0) {
      const pause = pauseFor(wait, Math.random());
      wait = nextWait(wait);
      useHearing.setState({
        status: 'retrying',
        error: 'the connection to this server was lost',
        retryAt: Date.now() + pause,
      });
      retry = window.setTimeout(() => followers > 0 && open(useHearing.getState().call), pause);
    }
  };
}

function take(): void {
  drain = 0;
  const now = Date.now();
  const s = useHearing.getState();
  const msgs = pending;
  pending = [];
  let changed: Partial<State> = {};
  for (const m of msgs) {
    const p = apply({ ...s, ...changed } as State, m, now, seen);
    if (p) changed = { ...changed, ...p };
  }
  if (changed.spots) {
    // (kept a week, and so many)
    let sp = changed.spots;
    const old = now - KEEP_MS;
    if (sp.length && sp[0]!.tMs < old) sp = sp.filter((x) => x.tMs >= old);
    if (sp.length > KEEP) sp = sp.slice(sp.length - KEEP);
    changed.spots = sp;
    for (const x of sp) if (!asked.has(x.rx)) toAsk.add(x.rx);
  }
  useHearing.setState(changed);
  askNow();
}

/** The receivers not yet asked about, asked about (their rig, antenna, decoder). */
function askNow(): void {
  if (!ws || ws.readyState !== WebSocket.OPEN || !toAsk.size) return;
  const calls = [...toAsk];
  toAsk = new Set();
  const t = Date.now();
  for (const c of calls) {
    asked.add(c);
    askedAt.set(c, t);
  }
  ws.send(JSON.stringify({ rx: calls }));
}

/** Stations' records at PSK Reporter wanted (whether they report, what with): asked for with the next batch. */
export function askAbout(calls: string[]): void {
  for (const c of calls) if (c && !asked.has(c)) toAsk.add(c);
}

/** Asked about long enough ago, over this connection, that no record means it has none (it doesn't report). */
export function askedLongAgo(call: string, now = Date.now()): boolean {
  const t = askedAt.get(call);
  return t !== undefined && now - t > 20_000 && !!ws && ws.readyState === WebSocket.OPEN;
}

/** Spots of `call` followed (as long as anything follows it): stop following with the function given. */
export function follow(call: string): () => void {
  call = call.trim().toUpperCase();
  if (!call) return () => {};
  const s = useHearing.getState();
  if (s.call !== call) {
    // (another call: what was had of the last one goes)
    close();
    seen = new Set();
    asked = new Set();
    toAsk = new Set();
    askedAt = new Map();
    useHearing.setState({ ...EMPTY(), call, startedMs: Date.now() });
  }
  followers++;
  if (!ws && !retry) open(call);
  flush ||= window.setInterval(askNow, 2000);
  let done = false;
  return () => {
    if (done) return;
    done = true;
    if (--followers > 0) return;
    close();
    useHearing.setState({ status: 'off', error: '' });
  };
}

function close(): void {
  window.clearTimeout(retry);
  retry = 0;
  wait = RETRY_FIRST;
  window.clearInterval(flush);
  flush = 0;
  const w = ws;
  ws = null;
  w?.close();
}

// ---------------------------------------------------------------------------------------------------------------
// What the map shows.

export type Modes = WorkedModes;
const FT = new Set(['FT8', 'FT4', 'FT2', 'FST4']);
export const modeIn = (mode: string, modes: Modes) => modes === 'any' || (modes === 'js8' ? mode === 'JS8' : modes === 'jtty' ? mode === 'JTTY' : modes === 'rtty' ? mode === 'RTTY' : modes === 'psk' ? /^Q?PSK\d*$/.test(mode) : FT.has(mode));

/** A receiver hearing me, over the spots chosen. */
export interface Hearer {
  call: string;
  grid: string;
  /** Spots of me. */
  n: number;
  best: number | null;
  /** The newest spot's SNR, and when. */
  last: number | null;
  lastMs: number;
  firstMs: number;
  /** When its newest spot came here (0: from the hours before). */
  gotMs: number;
  bands: string[];
  modes: string[];
  dxcc?: number;
}

export interface Choice {
  /** '' every band. */
  band: string;
  modes: Modes;
  sinceMs: number;
  /** A receiver's place passes (the window's continent and country filters). */
  ok?: (call: string) => boolean;
}

/** The spots chosen. */
export function chosenSpots(spots: readonly Spot[], p: Choice): Spot[] {
  return spots.filter((s) => s.tMs >= p.sinceMs && (!p.band || s.band === p.band) && modeIn(s.mode, p.modes) && (!p.ok || p.ok(s.rx)));
}

/** Each receiver hearing me in the spots chosen, the newest first. */
export function hearers(spots: readonly Spot[], p: Choice): Hearer[] {
  const by = new Map<string, Hearer & { bandSet: Set<string>; modeSet: Set<string> }>();
  for (const s of chosenSpots(spots, p)) {
    let h = by.get(s.rx);
    if (!h) {
      h = {
        call: s.rx,
        grid: s.rxGrid,
        n: 0,
        best: null,
        last: null,
        lastMs: 0,
        firstMs: s.tMs,
        gotMs: 0,
        bands: [],
        modes: [],
        bandSet: new Set(),
        modeSet: new Set(),
        ...(s.dxcc !== undefined ? { dxcc: s.dxcc } : {}),
      };
      by.set(s.rx, h);
    }
    h.n++;
    if (s.snr !== null && (h.best === null || s.snr > h.best)) h.best = s.snr;
    if (s.tMs >= h.lastMs) {
      h.lastMs = s.tMs;
      h.last = s.snr;
      if (s.rxGrid.length >= h.grid.length || !h.grid) h.grid = s.rxGrid || h.grid;
    }
    h.firstMs = Math.min(h.firstMs, s.tMs);
    h.gotMs = Math.max(h.gotMs, s.gotMs);
    h.bandSet.add(s.band);
    h.modeSet.add(s.mode);
  }
  return [...by.values()]
    .map(({ bandSet, modeSet, ...h }) => ({
      ...h,
      bands: [...bandSet],
      modes: [...modeSet],
    }))
    .sort((a, b) => b.lastMs - a.lastMs);
}

/** Receivers hearing me on each band (the modes and time chosen, every band), most first. */
export function byBand(spots: readonly Spot[], p: Omit<Choice, 'band'>): [string, number][] {
  const by = new Map<string, Set<string>>();
  for (const s of chosenSpots(spots, { ...p, band: '' })) {
    if (!s.band) continue;
    let set = by.get(s.band);
    if (!set) by.set(s.band, (set = new Set()));
    set.add(s.rx);
  }
  return [...by].map(([b, set]) => [b, set.size] as [string, number]).sort((a, b) => b[1] - a[1]);
}

/** Receivers hearing me in each time step (`stepMs`) from `sinceMs` to `now`: how it went. */
export function overTime(spots: readonly Spot[], p: Choice, now: number, stepMs: number): { t: number; n: number; best: number | null }[] {
  const steps = Math.max(1, Math.ceil((now - p.sinceMs) / stepMs));
  const out = Array.from({ length: steps }, (_, i) => ({
    t: p.sinceMs + i * stepMs,
    rx: new Set<string>(),
    best: null as number | null,
  }));
  for (const s of chosenSpots(spots, p)) {
    const o = out[Math.min(steps - 1, Math.floor((s.tMs - p.sinceMs) / stepMs))];
    if (!o) continue;
    o.rx.add(s.rx);
    if (s.snr !== null && (o.best === null || s.snr > o.best)) o.best = s.snr;
  }
  return out.map((o) => ({ t: o.t, n: o.rx.size, best: o.best }));
}

// ---------------------------------------------------------------------------------------------------------------
// The board's figures (for DX: which way, how far, how well).

/** The 16 points of the compass, from north. */
export const POINTS = ['N', 'NNE', 'NE', 'ENE', 'E', 'ESE', 'SE', 'SSE', 'S', 'SSW', 'SW', 'WSW', 'W', 'WNW', 'NW', 'NNW'];
export const pointOf = (deg: number) => POINTS[Math.round((((deg % 360) + 360) % 360) / 22.5) % 16]!;

export interface Placed {
  call: string;
  km: number | null;
  deg: number | null;
  best: number | null;
}

/** Receivers in each of the 16 directions from here (by the great circle's bearing): how many, the best, the furthest. */
export function sectors<T extends Placed>(ps: readonly T[]): { point: string; n: number; best: number | null; far: T | null }[] {
  const out = POINTS.map((point) => ({
    point,
    n: 0,
    best: null as number | null,
    far: null as T | null,
  }));
  for (const p of ps) {
    if (p.deg === null) continue;
    const s = out[POINTS.indexOf(pointOf(p.deg))]!;
    s.n++;
    if (p.best !== null && (s.best === null || p.best > s.best)) s.best = p.best;
    if (p.km !== null && (!s.far || p.km > (s.far.km ?? -1))) s.far = p;
  }
  return out;
}

/** Distance steps (km): the last open. */
export const KM_STEPS = [0, 500, 1000, 2000, 3000, 5000, 8000, 12000];
export const kmStepText = (i: number) => {
  const k = (v: number) => (v >= 1000 ? `${v / 1000}k` : `${v}`);
  const lo = KM_STEPS[i]!;
  const hi = KM_STEPS[i + 1];
  return hi === undefined ? `${k(lo)}+` : lo === 0 ? `< ${k(hi)}` : `${k(lo)}–${k(hi)}`;
};
export function byDistance<T extends Placed>(ps: readonly T[]): T[][] {
  const out: T[][] = KM_STEPS.map(() => []);
  for (const p of ps) {
    if (p.km === null) continue;
    let i = KM_STEPS.length - 1;
    while (i > 0 && p.km < KM_STEPS[i]!) i--;
    out[i]!.push(p);
  }
  return out;
}

/** Report steps (each receiver at its best, dB): the lowest of each; the last open below. */
export const SNR_BINS = [0, -5, -10, -15, -20, -Infinity];
export const snrBinText = (i: number) => {
  const lo = SNR_BINS[i]!;
  if (i === 0) return '≥ 0';
  if (lo === -Infinity) return `< ${SNR_BINS[i - 1]}`;
  return `${lo} to ${SNR_BINS[i - 1]! - 1}`;
};
export function bySignal<T extends Placed>(ps: readonly T[]): T[][] {
  const out: T[][] = SNR_BINS.map(() => []);
  for (const p of ps) {
    if (p.best === null) continue;
    out[SNR_BINS.findIndex((lo) => p.best! >= lo)]!.push(p);
  }
  return out;
}

/** A receiver that's this station itself (its own reports of me: its skimmer, its decoders' uploads): the same call
 * (any /P or prefix aside), or a UK one with its nation's letter (M9PSY as MM9PSY, G4ABC as GW4ABC). */
export function isMine(rx: string, me: string): boolean {
  const base = (c: string) =>
    c
      .toUpperCase()
      .split('/')
      .sort((a, b) => b.length - a.length)[0] ?? '';
  const a = base(rx);
  const b = base(me);
  if (!a || !b) return false;
  if (a === b) return true;
  const ukNation = /^(M|G|2[EM]?)[DIJMUW]?/;
  const strip = (c: string) => (/^(M|G|2)/.test(c) ? c.replace(ukNation, (m) => m[0]!) : c);
  return /^(M|G|2)/.test(a) && strip(a) === strip(b);
}
