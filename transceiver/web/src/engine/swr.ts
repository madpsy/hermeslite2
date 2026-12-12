// The SWR sweep: the server steps a steady carrier of about 50 mW across each band asked for and reads the forward and
// reflected power at each frequency (its sweep.rs). The Transmit panel carries the messages on /ws/tx and renews the
// transmitter's lease while one runs; the window (ui/SwrSweep.tsx) asks for them, draws them and reads the ones kept.
// What a chart says of a band (its lowest and highest, where it's usable) is worked out here.

import { create } from 'zustand';
import type { SweepBandPlan, SweepPlan, SweepState } from '../wire/gen/control_pb';

/** A frequency measured. `swr`: null where too little power was read to say. */
export interface Point {
  hz: number;
  fwdW: number;
  revW: number;
  swr: number | null;
  fwdRaw: number;
  revRaw: number;
  zeroRaw: number;
}
export interface Band {
  band: string;
  lo: number;
  hi: number;
  /** The parts of it where transmitting is allowed: from, to (Hz). */
  parts: [number, number][];
  points: Point[];
  /** How many it will have (0: not known, one read back). */
  planned: number;
  done: boolean;
  note: string;
}
export interface Best {
  band: string;
  swr: number | null;
  hz: number;
}
/** A sweep kept on the server. */
export interface Info {
  id: number;
  at_ms: number;
  mac: string;
  radio: string;
  antenna: string;
  name: string;
  best: Best[];
}
export interface Saved extends Info {
  bands: Band[];
}

export type Phase = 'idle' | 'listening' | 'measuring' | 'done' | 'stopped' | 'refused';

interface Store {
  connected: boolean;
  open: boolean;
  plan: SweepPlan | null;
  /** The sweep running, or the last one run here. */
  phase: Phase;
  /** The bands asked for (lowest first), and what has been measured of each. */
  asked: string[];
  bands: Band[];
  now: string;
  reason: string;
  /** Its id among the ones kept, once over (0: none). */
  saved: number;
  /** Where the transmitter is, Hz (null: no receiver). */
  hz: number | null;
}
const FRESH = { phase: 'idle' as Phase, asked: [] as string[], bands: [] as Band[], now: '', reason: '', saved: 0 };
export const useSwr = create<Store>(() => ({ connected: false, open: false, plan: null, hz: null, ...FRESH }));

export const running = (p: Phase): boolean => p === 'listening' || p === 'measuring';

type Send = (m: unknown) => number;
let send: Send | null = null;
let id = 0;

export function attach(s: Send | null): void {
  send = s;
  const st = useSwr.getState();
  // (the server ends a sweep with its connection)
  useSwr.setState({ connected: !!s, ...(running(st.phase) ? { phase: 'stopped' as Phase, reason: 'the connection to the server went' } : {}) });
}

export const askPlan = (points: number): void => void send?.({ case: 'sweepPlanGet', value: { points } });

export function start(bands: string[], points: number): void {
  if (!send || running(useSwr.getState().phase)) return;
  id = (id + 1) >>> 0;
  useSwr.setState({ ...FRESH, phase: 'listening', asked: bands });
  send({ case: 'sweepStart', value: { id, bands, points } });
}

let last = '';
/** The radio in hand (its id): another than the last sweep's, and what that measured is put away (it's kept). */
export function forget(radio: string): void {
  if (radio && last && radio !== last) useSwr.setState({ ...FRESH, plan: null });
  if (radio) last = radio;
}

export const stop = (): void => void send?.({ case: 'sweepStop', value: {} });

export const receivedPlan = (plan: SweepPlan): void => useSwr.setState({ plan });

export function receivedState(s: SweepState): void {
  if (s.id !== id) return;
  useSwr.setState((st) => {
    const u = s.update;
    let bands = st.bands;
    if (u) {
      const b: Band = {
        band: u.band,
        lo: u.loHz,
        hi: u.hiHz,
        parts: pairs(u.parts),
        points: u.points.map((p) => ({ hz: p.freqHz, fwdW: p.fwdW, revW: p.revW, swr: p.swr ?? null, fwdRaw: p.fwdRaw, revRaw: p.revRaw, zeroRaw: p.zeroRaw })),
        planned: u.planned,
        done: u.done,
        note: u.note,
      };
      bands = bands.some((x) => x.band === b.band) ? bands.map((x) => (x.band === b.band ? b : x)) : [...bands, b];
    }
    // (a band the sweep has gone on from, all of it measured: the state that said so was the next one's)
    bands = bands.map((b) => (b.band !== s.band && !b.done && !b.note && b.planned > 0 && b.points.length >= b.planned ? { ...b, done: true } : b));
    return { bands, phase: s.state as Phase, now: s.band, reason: s.reason, saved: Number(s.saved) };
  });
}

function pairs(v: readonly number[]): [number, number][] {
  const out: [number, number][] = [];
  for (let i = 0; i + 1 < v.length; i += 2) out.push([v[i]!, v[i + 1]!]);
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// The ones kept

async function ask<T>(path: string, init?: RequestInit): Promise<T> {
  let r: Response;
  try {
    r = await fetch(`/api/sweeps${path}`, init);
  } catch {
    throw new Error('the server didn’t answer');
  }
  const v = (await r.json().catch(() => null)) as (T & { error?: string }) | null;
  if (r.ok && v) return v;
  throw new Error(v?.error || `the server said ${r.status}`);
}

interface RawPoint {
  hz: number;
  fwd_w: number;
  rev_w: number;
  swr: number | null;
  fwd_raw: number;
  rev_raw: number;
  zero_raw: number;
}
interface RawBand {
  band: string;
  lo_hz: number;
  hi_hz: number;
  parts: [number, number][];
  points: RawPoint[];
  done: boolean;
  note: string;
}

export const list = (): Promise<Info[]> => ask('');
export async function get(n: number): Promise<Saved> {
  const s = await ask<Info & { bands: RawBand[] }>(`/${n}`);
  return {
    ...s,
    bands: s.bands.map((b) => ({
      band: b.band,
      lo: b.lo_hz,
      hi: b.hi_hz,
      parts: b.parts,
      points: b.points.map((p) => ({ hz: p.hz, fwdW: p.fwd_w, revW: p.rev_w, swr: p.swr, fwdRaw: p.fwd_raw, revRaw: p.rev_raw, zeroRaw: p.zero_raw })),
      planned: 0,
      done: b.done,
      note: b.note,
    })),
  };
}
export const rename = (n: number, name: string): Promise<unknown> =>
  ask(`/${n}`, { method: 'PATCH', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name }) });
export const remove = (n: number): Promise<unknown> => ask(`/${n}`, { method: 'DELETE' });

// ---------------------------------------------------------------------------------------------------------------
// Reading a band

/** From here up it's an open or a short as far as the meter can tell (all of the power back): shown as infinite. */
export const OPEN = 100;
/** The charts' scale ends here at most: above it the line runs along the top. */
export const TOP = 20;

export function swrText(v: number | null): string {
  if (v === null) return '—';
  if (v >= OPEN) return '∞';
  return v < 10 ? v.toFixed(2) : v.toFixed(v < 20 ? 1 : 0);
}

/** Return loss, dB (positive; 0 for an open). */
export function returnLoss(v: number): number {
  const rho = (v - 1) / (v + 1);
  return rho <= 1e-3 ? 60 : -20 * Math.log10(rho);
}

export const mhz = (hz: number): string => (hz / 1e6).toFixed(4);
export const khz = (hz: number): string => `${(hz / 1e3).toFixed(hz < 99_950 ? 1 : 0)} kHz`;
/** "57 mW", "2.1 mW", "0.02 mW". */
export const mw = (w: number): string => {
  const m = w * 1e3;
  return `${m >= 10 ? m.toFixed(0) : m >= 1 ? m.toFixed(1) : m.toFixed(2)} mW`;
};

type Known = Point & { swr: number };
const known = (p: Point[]): Known[] => p.filter((x): x is Known => x.swr !== null);

/** The lowest and the highest SWR measured (the first of equals). */
export function extremes(points: Point[]): { low: Known; high: Known } | null {
  const k = known(points);
  if (!k.length) return null;
  return { low: k.reduce((a, b) => (b.swr < a.swr ? b : a)), high: k.reduce((a, b) => (b.swr > a.swr ? b : a)) };
}

/** Whether it reads the same at each (as it's written): no lowest or highest to speak of. */
export const flat = (e: { low: Known; high: Known }): boolean => swrText(e.low.swr) === swrText(e.high.swr);

/** The points that follow on from each other, to be joined by a line: apart where a reading is missing and from one
 * allowed part of the band to the next. */
export function runs(b: Pick<Band, 'points' | 'parts'>): Known[][] {
  const part = (hz: number) => b.parts.findIndex(([lo, hi]) => hz >= lo && hz <= hi);
  const out: Known[][] = [];
  let cur: Known[] = [];
  let at = -2;
  for (const p of [...b.points].sort((x, y) => x.hz - y.hz)) {
    const n = part(p.hz);
    if (p.swr === null || n !== at) {
      if (cur.length) out.push(cur);
      cur = [];
    }
    if (p.swr !== null) cur.push(p as Known);
    at = p.swr === null ? -2 : n;
  }
  if (cur.length) out.push(cur);
  return out;
}

/** Where the SWR is `max` or less: from, to (Hz), a straight line taken between neighbouring points. To the edge of the
 * band where the point beside the edge is (they're measured just inside it). */
export function usable(b: Pick<Band, 'points' | 'parts'>, max: number): [number, number][] {
  const out: [number, number][] = [];
  for (const r of runs(b)) {
    const step = r.length > 1 ? (r[r.length - 1]!.hz - r[0]!.hz) / (r.length - 1) : 0;
    const part = b.parts.find(([lo, hi]) => r[0]!.hz >= lo && r[0]!.hz <= hi);
    const near = Math.max(1_000, step);
    let from: number | null = null;
    r.forEach((p, i) => {
      const ok = p.swr <= max;
      const was = r[i - 1];
      const cross = was && was.swr <= max !== ok ? was.hz + ((max - was.swr) / (p.swr - was.swr)) * (p.hz - was.hz) : null;
      if (ok && from === null) from = cross ?? (part && p.hz - part[0] <= near ? part[0] : p.hz);
      if (!ok && from !== null) {
        out.push([from, cross ?? was!.hz]);
        from = null;
      }
    });
    if (from !== null) {
      const last = r[r.length - 1]!.hz;
      out.push([from, part && part[1] - last <= near ? part[1] : last]);
    }
  }
  return out.filter(([a, z]) => z > a);
}

/** The usable ranges written out, at most `most` of them (a band allowed in many small parts has as many). */
export function rangesText(v: [number, number][], most = 4): string[] {
  const t = v.slice(0, v.length > most ? most - 1 : most).map(([a, z]) => `${mhz(a)}–${mhz(z)} MHz (${khz(z - a)})`);
  const rest = v.slice(t.length);
  return rest.length ? [...t, `and ${rest.length} more, to ${mhz(rest[rest.length - 1]![1])} MHz`] : t;
}

/** How much of a band there is to use, Hz. */
export const width = (v: [number, number][]): number => v.reduce((s, [a, z]) => s + z - a, 0);

/** A band in a line. */
export function verdict(b: Band, max: number): { text: string; tone: 'ok' | 'part' | 'no' | '' } {
  const e = extremes(b.points);
  if (!e) return { text: b.points.length ? 'Too little power read to say' : '', tone: '' };
  const lim = `${+max.toFixed(1)}:1`;
  if (e.low.swr >= OPEN) return { text: 'All of the power comes back: nothing connected, or a short', tone: 'no' };
  const u = usable(b, max);
  const w = width(u);
  const all = width(b.parts);
  // (a band not all measured: nothing's said of the rest of it)
  const some = b.done ? '' : ' so far';
  if (b.done && all > 0 && w >= all * 0.999) return { text: `The whole band is usable at ${lim}`, tone: 'ok' };
  if (w > 0) return { text: `${khz(w)} of ${khz(all)} usable at ${lim}${some}`, tone: 'part' };
  return { text: `None of it usable at ${lim}${some}`, tone: 'no' };
}

/** What the place of the lowest SWR says: at an end of the band, it may lie beyond it. */
export function hint(b: Band): string {
  const e = extremes(b.points);
  if (!b.done || !e || e.low.swr >= 10 || e.high.swr - e.low.swr < 0.2 || b.points.length < 5) return '';
  const hz = b.points.map((p) => p.hz);
  if (e.low.hz <= Math.min(...hz)) return 'Lowest at the bottom edge: its best may be below the band';
  if (e.low.hz >= Math.max(...hz)) return 'Lowest at the top edge: its best may be above the band';
  return '';
}

/** The top of the charts' scale: the least of these that holds everything drawn (the limit's line too). */
export function scaleTop(bands: Band[], max: number): number {
  const hi = Math.max(max * 1.1, ...bands.map((b) => extremes(b.points)?.high.swr ?? 1));
  return [2, 3, 5, 10, TOP].find((t) => hi <= t) ?? TOP;
}

export function csv(bands: Band[], i: { at: number; radio: string; antenna: string; name: string }): string {
  const q = (s: string) => (/[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s);
  const head = 'time_utc,radio,antenna,name,band,freq_hz,forward_w,reflected_w,swr,return_loss_db,forward_counts,reflected_counts,reflected_zero_counts';
  const own = [new Date(i.at).toISOString(), q(i.radio), q(i.antenna), q(i.name)];
  const rows = bands.flatMap((b) =>
    b.points.map((p) =>
      [
        ...own,
        b.band,
        Math.round(p.hz),
        p.fwdW.toFixed(6),
        p.revW.toFixed(6),
        p.swr === null ? '' : p.swr >= OPEN ? 'inf' : p.swr.toFixed(3),
        p.swr === null ? '' : returnLoss(p.swr).toFixed(2),
        p.fwdRaw.toFixed(1),
        p.revRaw.toFixed(1),
        p.zeroRaw.toFixed(1),
      ].join(','),
    ),
  );
  return [head, ...rows].join('\n');
}

/** The band a frequency is in, of those there are. */
export const bandAt = (bands: SweepBandPlan[], hz: number | null): string | null => (hz === null ? null : (bands.find((b) => b.hiHz > b.loHz && hz >= b.loHz && hz <= b.hiHz)?.band ?? null));
