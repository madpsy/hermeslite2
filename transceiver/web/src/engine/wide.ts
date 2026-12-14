// The whole band's spectrum for a small graph (the RX filters panel's). From the lines the page already gets, while a
// pane shows the whole band (the overview, as a rule): nothing more is asked of the server then. With none (the
// overview zoomed in or off, a phone), a small view of its own, from the snapshots only (never a DDC), until one does
// again or the graph goes. Of one band alone, always a view of its own: the snapshot's bins in that band as they are
// (4.7 kHz each, a few dozen of them), where a pane's lines of the whole band have one point for five or six.

import { SourcePref } from '../wire/gen/control_pb';

export interface WideLine {
  /** dBm at the antenna, in the source's resolution bandwidth. */
  db: Float32Array;
  firstHz: number;
  hzPerPt: number;
}

/** Our own view's clientRef: no pane's key. */
export const WIDE_REF = 0xffff_fff0;
const TOP_HZ = 38.4e6;
/** A pane this wide or wider shows the whole band, near enough. */
const WHOLE = 0.98 * TOP_HZ;
/** The snapshot's bins: the first centred on 0 Hz. */
const BIN_HZ = TOP_HZ / 8192;
/** A whole number of the snapshot's 8192 bins to each, so all have the same bias. */
const POINTS = 1024;
const LINES_PER_S = 5;
/** How long a pane has to send a line before it's taken that none shows the whole band (they send one a second at
 * least), and how long one must have shown it before our own view is let go of (zooming in and out). */
export const WAIT_MS = 1300;
export const KEEP_MS = 3000;

type Sub = (l: WideLine | null) => void;
type Send = (m: never) => void;

export interface Band {
  lo: number;
  hi: number;
}

interface Want {
  centerHz: number;
  spanHz: number;
  widthPx: number;
}

/** Our own view's range: the whole band, or the bins in `b` and three past each edge, one to a point (16 at least: the
 * server's fewest). */
export function wantFor(b: Band | null): Want {
  if (!b) return { centerHz: TOP_HZ / 2, spanHz: TOP_HZ, widthPx: POINTS };
  let k0 = Math.floor(b.lo / BIN_HZ) - 3;
  let k1 = Math.ceil(b.hi / BIN_HZ) + 3;
  while (k1 - k0 + 1 < 16) {
    k0--;
    k1++;
  }
  const n = k1 - k0 + 1;
  return { centerHz: ((k0 + k1) / 2) * BIN_HZ, spanHz: n * BIN_HZ, widthPx: n };
}

const subs = new Set<Sub>();
/** One band only, or the whole of it. */
let band: Band | null = null;
let send: Send | null = null;
let bound = false;
/** The pane's view in use: it shows the whole band. */
let pane: number | null = null;
/** Our own: asked for (its id once it's there). */
let asked = false;
let askedFor: Band | null = null;
let own: number | null = null;
let waiting: ReturnType<typeof setTimeout> | null = null;
let letting: ReturnType<typeof setTimeout> | null = null;

const publish = (l: WideLine | null) => {
  for (const f of subs) f(l);
};
const stop = (t: ReturnType<typeof setTimeout> | null): null => {
  if (t !== null) clearTimeout(t);
  return null;
};
const drop = (id: number) => send?.({ case: 'viewDelete', value: { viewId: id } } as never);

function ask(): void {
  waiting = stop(waiting);
  letting = stop(letting);
  if (!send || !bound || asked || pane !== null || !subs.size) return;
  asked = true;
  askedFor = band;
  send({
    case: 'viewCreate',
    value: {
      clientRef: BigInt(WIDE_REF),
      params: { ...wantFor(band), lineRate: LINES_PER_S, thresholdCdb: 200, source: SourcePref.SNAPSHOT_ONLY },
    },
  } as never);
}

function letGo(): void {
  letting = stop(letting);
  // (asked for but not there yet: deleted as it comes, unless it's wanted again by then)
  if (own === null) return;
  drop(own);
  own = null;
  asked = false;
}

/** Wait for a pane's line a moment, then ask (for one band, at once: no pane's will do). */
function wait(): void {
  if (band) return ask();
  if (bound && subs.size && pane === null && !asked && waiting === null) waiting = setTimeout(ask, WAIT_MS);
}

/** The page's socket. */
export function attach(s: Send): void {
  send = s;
}

/** A radio taken (its views are all new), or let go of. */
export function onBound(b: boolean): void {
  bound = b;
  pane = own = null;
  asked = false;
  waiting = stop(waiting);
  letting = stop(letting);
  publish(null);
  wait();
}

/** Show one band, or the whole of it (null). The lines published from here on are of that. */
export function setBand(b: Band | null): void {
  if (b === band || (b && band && b.lo === band.lo && b.hi === band.hi)) return;
  band = b;
  if (b) {
    pane = null;
    letting = stop(letting);
  }
  if (own !== null) send?.({ case: 'viewUpdate', value: { viewId: own, params: wantFor(b) } } as never);
  else wait();
}

/** The server's word that our view is there. */
export function onView(id: number): void {
  own = id;
  // (the band changed since it was asked for, perhaps)
  if (subs.size && askedFor !== band) send?.({ case: 'viewUpdate', value: { viewId: id, params: wantFor(band) } } as never);
  if (!subs.size) letGo();
  else if (pane !== null && letting === null) letting = setTimeout(letGo, KEEP_MS);
}

/** Whether view `id` is our own. */
export const isOwn = (id: number): boolean => own === id;

/** A line as it comes, a pane's or our own. `l.db` is only good during the call. */
export function onLine(viewId: number, l: WideLine): void {
  if (!subs.size) return;
  if (viewId === own) {
    // (not a line of the range before, still on its way)
    const w = wantFor(band);
    if (pane === null && l.db.length === w.widthPx && Math.abs(l.firstHz - l.hzPerPt / 2 - (w.centerHz - w.spanHz / 2)) < 1) publish(l);
    return;
  }
  if (band) return;
  const whole = l.db.length * l.hzPerPt >= WHOLE;
  if (pane === null && whole) {
    pane = viewId;
    waiting = stop(waiting);
    if (own !== null) letting = setTimeout(letGo, KEEP_MS);
  }
  if (viewId !== pane) return;
  if (whole) publish(l);
  else gone(viewId);
}

/** A pane's view closed, paused or zoomed in: ours from here, what was shown staying up until its first line (or
 * another pane's). */
export function gone(viewId: number): void {
  if (pane !== viewId) return;
  pane = null;
  ask();
}

/** Each line as it comes (null: the radio has gone), until the function returned is called. */
export function subscribe(f: Sub): () => void {
  subs.add(f);
  wait();
  return () => {
    subs.delete(f);
    if (subs.size) return;
    pane = null;
    waiting = stop(waiting);
    letGo();
  };
}

export interface Columns {
  /** The mean power, and the strongest, in each column, dB (NaN: outside the data). */
  avg: Float32Array;
  peak: Float32Array;
}

/** A line in `n` columns on a log scale, `f0`–`f1` Hz: each has the points whose centres are in it (where a
 * column is narrower than a point, the level between those either side). Both are kept, as a column near the top has many more points than one at the
 * bottom: the strongest of more points is higher for the same noise, and a mean loses a narrow signal among them. */
export function columns(l: WideLine, n: number, f0: number, f1: number): Columns {
  const avg = new Float32Array(n).fill(NaN);
  const peak = new Float32Array(n).fill(NaN);
  const start = l.firstHz - 0.5 * l.hzPerPt;
  const end = l.firstHz + (l.db.length - 0.5) * l.hzPerPt;
  const edge = (i: number) => f0 * Math.pow(f1 / f0, i / n);
  const at = (hz: number) => (hz - l.firstHz) / l.hzPerPt;
  for (let i = 0; i < n; i++) {
    const lo = edge(i);
    const hi = edge(i + 1);
    const mid = Math.sqrt(lo * hi);
    if (mid < start) continue;
    if (mid > end) break;
    const a = Math.max(0, Math.ceil(at(lo)));
    const b = Math.min(l.db.length, Math.ceil(at(hi)));
    if (at(hi) - at(lo) < 1 || b <= a) {
      const k = Math.max(0, Math.min(l.db.length - 1, at(mid)));
      const k0 = Math.floor(k);
      const d0 = l.db[k0]!;
      avg[i] = peak[i] = d0 + (k - k0) * (l.db[Math.min(l.db.length - 1, k0 + 1)]! - d0);
      continue;
    }
    let sum = 0;
    let top = -Infinity;
    for (let k = a; k < b; k++) {
      const d = l.db[k]!;
      sum += Math.pow(10, d / 10);
      if (d > top) top = d;
    }
    avg[i] = 10 * Math.log10(sum / (b - a));
    peak[i] = top;
  }
  return { avg, peak };
}

export interface Range {
  lo: number;
  hi: number;
}

/** The levels to show `c` between, dB: from just below the quietest to just above the strongest, at least 50 dB; from
 * `was`, part of the way for the `dt` s since, so it doesn't jump about. */
export function rangeFor(c: Columns, was: Range | null, dt = 0): Range {
  const a = Array.from(c.avg).filter(Number.isFinite).sort((x, y) => x - y);
  if (!a.length) return was ?? { lo: -140, hi: -60 };
  const floor = a[Math.floor(a.length * 0.05)]!;
  let top = -Infinity;
  for (const p of c.peak) if (p > top) top = p;
  const lo = floor - 4;
  const hi = Math.max(lo + 50, top + 4);
  if (!was) return { lo, hi };
  const k = 1 - Math.exp(-dt / 1.5);
  return { lo: was.lo + k * (lo - was.lo), hi: was.hi + k * (hi - was.hi) };
}

/** `now` eased into `was`, dB, `dt` s since: the mean over a quarter of a second or so, the strongest up at once and down
 * over half a second. The lines' rate is the operator's; what's seen here isn't to flicker with it. */
export function ease(was: Columns | null, now: Columns, dt: number): Columns {
  if (!was || was.avg.length !== now.avg.length) return now;
  const ka = 1 - Math.exp(-dt / 0.25);
  const kp = 1 - Math.exp(-dt / 0.5);
  const mix = (a: number, b: number, k: number) => (Number.isFinite(a) ? a + k * (b - a) : b);
  return {
    avg: now.avg.map((v, i) => mix(was.avg[i]!, v, ka)),
    peak: now.peak.map((v, i) => (v > was.peak[i]! ? v : mix(was.peak[i]!, v, kp))),
  };
}

/** Frequencies to mark across `f0`–`f1` Hz: three to six round ones, and the decimals (of MHz) they need. */
export function ticks(f0: number, f1: number): { hz: number[]; digits: number } {
  const steps: [number, number][] = [[10e3, 2], [20e3, 2], [50e3, 2], [100e3, 1], [200e3, 1], [500e3, 1], [1e6, 0], [2e6, 0], [5e6, 0], [10e6, 0]];
  const [step, digits] = steps.find(([s]) => Math.floor(f1 / s + 1e-9) - Math.ceil(f0 / s - 1e-9) + 1 <= 6) ?? steps.at(-1)!;
  const hz: number[] = [];
  for (let k = Math.ceil(f0 / step - 1e-9); k * step <= f1 + 1e-3; k++) hz.push(k * step);
  return { hz, digits };
}
