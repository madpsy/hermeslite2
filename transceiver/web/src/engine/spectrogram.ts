// The spectrogram (the radio's last hour of full-band snapshots, a row a UTC second: server engine/src/spectrogram.rs)
// on the page: its images decoded, kept in a ring of a row a second at one column geometry, and the view over it
// (the span that grows a minute at a time to the hour, then rolls; zoom and pan within the hour and 0–30.72 MHz).
//
// The server never sends more than a screen at once and then a row a second, so the page keeps what it was sent: an
// image binned coarser than a second fills each of its seconds with its row (replaced by finer rows when those come),
// and seconds nothing came for are zero (no data).

export const ROWS = 3600;
export const BIN_HZ = 76.8e6 / 16384;
export const BINS = 6554;
export const TOP_HZ = BINS * BIN_HZ;
export const MIN_SPAN_HZ = 100e3;
export const MIN_SPAN_S = 30;
export const STATS = ['Mean', 'Peak', 'Floor'] as const;
export const FLAG_KEYED = 1;
export const FLAG_CLIPPED = 2;
export const FLAG_GAIN = 4;

/** What the columns are: bins `firstBin + c·bpc` up to the next column's, of one statistic. */
export interface Geo {
  firstBin: number;
  bpc: number;
  cols: number;
  binHz: number;
  stat: number;
  dbMin: number;
  dbStep: number;
}

export interface State {
  kept: boolean;
  generation: number;
  /** UTC s; 0 none. */
  oldest: number;
  newest: number;
}

export interface Img {
  seq: number;
  live: boolean;
  state: State;
  t0: number;
  spr: number;
  rows: number;
  geo: Geo;
  data: Uint8Array;
  counts: Uint8Array;
  flags: Uint8Array;
}

/** A column's low edge and width, Hz. */
export function colSpan(g: Geo, c: number): [number, number] {
  return [(g.firstBin + c * g.bpc - 0.5) * g.binHz, g.bpc * g.binHz];
}

/** The column at `hz` (fractional; may be outside 0..cols). */
export function colAt(g: Geo, hz: number): number {
  return (hz / g.binHz + 0.5 - g.firstBin) / g.bpc;
}

/** The geometry's span, Hz. */
export function geoRange(g: Geo): [number, number] {
  return [(g.firstBin - 0.5) * g.binHz, (g.firstBin + g.cols * g.bpc - 0.5) * g.binHz];
}

export function sameGeo(a: Geo, b: Geo): boolean {
  return a.firstBin === b.firstBin && a.bpc === b.bpc && a.cols === b.cols && a.stat === b.stat;
}

/** A code's dBm (null: no data). */
export function dbmOf(g: Pick<Geo, 'dbMin' | 'dbStep'>, code: number): number | null {
  return code === 0 ? null : g.dbMin + (code - 1) * g.dbStep;
}

/** The server's coding undone: each byte its difference from the one above (the first row's from its left). */
export function undelta(d: Uint8Array, cols: number): Uint8Array {
  const out = new Uint8Array(d.length);
  for (let i = 0; i < d.length; i++) {
    const prev = i >= cols ? out[i - cols]! : i > 0 ? out[i - 1]! : 0;
    out[i] = (d[i]! + prev) & 255;
  }
  return out;
}

/** Raw deflate undone, by the browser. */
export async function inflate(b: Uint8Array): Promise<Uint8Array> {
  const s = new Blob([b as BlobPart]).stream().pipeThrough(new DecompressionStream('deflate-raw'));
  return new Uint8Array(await new Response(s).arrayBuffer());
}

/** The span shown when following now: what's held rounded up to whole minutes, from one to sixty. */
export function spanFor(held: { oldest: number; newest: number } | null): number {
  if (!held || !held.newest) return 60;
  const secs = held.newest - held.oldest + 1;
  return Math.min(ROWS, Math.max(60, Math.ceil(secs / 60) * 60));
}

/** A row a second at one geometry, the last hour: slot s mod 3600 holds second s while it's within the hour from the
 * newest. */
export class Ring {
  readonly data: Uint8Array;
  readonly sec = new Float64Array(ROWS).fill(-1);
  /** The seconds a slot's row stood for (1: its own; more: a coarser row's, replaced by a finer one when it comes). */
  readonly res = new Uint16Array(ROWS);
  readonly count = new Uint8Array(ROWS);
  readonly flags = new Uint8Array(ROWS);
  newest: number | null = null;
  /** The last second an image has covered (with data or none): live rows are asked for after it. */
  covered: number | null = null;
  generation = -1;
  /** Writes so far: each put or advance one more. A viewer drawing this ring keeps the count it last uploaded at, and
   * uploads what `changed` says since (several viewers on one ring each catch up on their own). */
  writes = 1;
  /** The write that last changed each slot. */
  readonly stamp = new Float64Array(ROWS);
  /** The write that last changed every slot (a jump past the hour). */
  allAt = 1;

  constructor(readonly geo: Geo) {
    this.data = new Uint8Array(ROWS * geo.cols);
  }

  static slot(s: number): number {
    return ((s % ROWS) + ROWS) % ROWS;
  }

  private zero(slot: number): void {
    this.data.fill(0, slot * this.geo.cols, (slot + 1) * this.geo.cols);
    this.sec[slot] = -1;
    this.res[slot] = 0;
    this.count[slot] = 0;
    this.flags[slot] = 0;
    this.stamp[slot] = this.writes;
  }

  /** The slots changed since write `since` ('all': everything, or more than that's worth listing). */
  changed(since: number): number[] | 'all' {
    if (this.allAt > since) return 'all';
    const out: number[] = [];
    for (let k = 0; k < ROWS; k++) if (this.stamp[k]! > since) out.push(k);
    return out.length > ROWS / 2 ? 'all' : out;
  }

  /** The newest second is now `n`: the slots of the seconds skipped emptied (what they held is an hour old). */
  advance(n: number): void {
    if (this.newest !== null && n <= this.newest) return;
    this.writes++;
    if (this.newest === null || n - this.newest >= ROWS) {
      for (let k = 0; k < ROWS; k++) this.zero(k);
      this.allAt = this.writes;
      this.newest = n;
      return;
    }
    for (let s = this.newest + 1; s <= n; s++) this.zero(Ring.slot(s));
    if (n > this.newest) this.newest = n;
  }

  /** Whether second `s` is in the hour this ring covers. */
  inHour(s: number): boolean {
    return this.newest !== null && s <= this.newest && s > this.newest - ROWS;
  }

  /** An image of this geometry into the ring: each row into each of its seconds, unless a finer row is there. */
  put(img: Img): void {
    if (img.state.newest) this.advance(img.state.newest);
    this.writes++;
    if (img.rows) this.covered = Math.max(this.covered ?? -Infinity, img.t0 + img.rows * img.spr - 1);
    const cols = this.geo.cols;
    for (let r = 0; r < img.rows; r++) {
      const row = img.data.subarray(r * cols, (r + 1) * cols);
      for (let k = 0; k < img.spr; k++) {
        const s = img.t0 + r * img.spr + k;
        if (!this.inHour(s)) continue;
        const slot = Ring.slot(s);
        if (this.sec[slot] === s && this.res[slot] && this.res[slot]! < img.spr) continue;
        this.data.set(row, slot * cols);
        this.sec[slot] = s;
        this.res[slot] = img.counts[r] ? img.spr : 0;
        this.count[slot] = img.counts[r]!;
        this.flags[slot] = img.flags[r]!;
        this.stamp[slot] = this.writes;
      }
    }
  }

  /** The code at second `s`, column `c` (0: none). */
  at(s: number, c: number): number {
    const slot = Ring.slot(s);
    if (!this.inHour(s) || this.sec[slot] !== s || c < 0 || c >= this.geo.cols) return 0;
    return this.data[slot * this.geo.cols + c]!;
  }

  /** The coarsest row (seconds it stood for) among seconds `t0..t1` held (0: none held). */
  coarsest(t0: number, t1: number): number {
    let m = 0;
    for (let s = Math.max(t0, (this.newest ?? 0) - ROWS + 1); s < t1; s++) {
      const slot = Ring.slot(s);
      if (this.sec[slot] === s) m = Math.max(m, this.res[slot]!);
    }
    return m;
  }

  /** The newest second this ring has a row for (null: none). */
  lastHeld(): number | null {
    if (this.newest === null) return null;
    for (let s = this.newest; s > this.newest - ROWS; s--) if (this.sec[Ring.slot(s)] === s && this.count[Ring.slot(s)]) return s;
    return null;
  }
}

/** What's on screen: seconds `t0..t1` (t1 not included) and `f0..f1` Hz. */
export interface View {
  t0: number;
  t1: number;
  f0: number;
  f1: number;
}

/** Where a view may go: the hour up to `tMax` (not included) and 0–30.72 MHz. */
export interface Bounds {
  tMax: number;
}

/** A view kept within the hour and the band, and no narrower than the least spans. */
export function clampView(v: View, b: Bounds): View {
  let dt = Math.min(ROWS, Math.max(MIN_SPAN_S, v.t1 - v.t0));
  let df = Math.min(TOP_HZ, Math.max(MIN_SPAN_HZ, v.f1 - v.f0));
  let t1 = Math.min(b.tMax, Math.max(b.tMax - ROWS + dt, v.t1));
  let f0 = Math.min(TOP_HZ - df, Math.max(0, v.f0));
  dt = Math.min(dt, ROWS);
  df = Math.min(df, TOP_HZ);
  t1 = Math.round(t1 * 1000) / 1000;
  return { t0: t1 - dt, t1, f0, f1: f0 + df };
}

/** Zoom one axis by `factor` (under 1: in) about `at`, a fraction across it (0: its start: the low frequency, or the
 * oldest second). */
export function zoom(v: View, axis: 'f' | 't', factor: number, at: number, b: Bounds): View {
  if (axis === 'f') {
    const anchor = v.f0 + at * (v.f1 - v.f0);
    const df = Math.min(TOP_HZ, Math.max(MIN_SPAN_HZ, (v.f1 - v.f0) * factor));
    return clampView({ ...v, f0: anchor - at * df, f1: anchor - at * df + df }, b);
  }
  const anchor = v.t0 + at * (v.t1 - v.t0);
  const dt = Math.min(ROWS, Math.max(MIN_SPAN_S, (v.t1 - v.t0) * factor));
  return clampView({ ...v, t0: anchor - at * dt, t1: anchor - at * dt + dt }, b);
}

/** Moved by `df` Hz and `dt` seconds. */
export function pan(v: View, df: number, dt: number, b: Bounds): View {
  return clampView({ t0: v.t0 + dt, t1: v.t1 + dt, f0: v.f0 + df, f1: v.f1 + df }, b);
}

/** Whether a view follows now (its newest edge at the hour's). */
export function following(v: View, b: Bounds): boolean {
  return v.t1 >= b.tMax - 0.5;
}

/** Automatic levels: the colour range from the codes in view, the noise's (the 5th percentile) less 3 dB to the
 * strongest (the 99.8th) plus 3, at least 30 dB. Null with nothing in view. */
export function autoLevels(codes: ArrayLike<number>, g: Pick<Geo, 'dbMin' | 'dbStep'>): [number, number] | null {
  const hist = new Uint32Array(256);
  let n = 0;
  for (let i = 0; i < codes.length; i++) {
    const c = codes[i]!;
    if (c) {
      hist[c]!++;
      n++;
    }
  }
  if (!n) return null;
  const q = (p: number) => {
    let acc = 0;
    for (let c = 1; c < 256; c++) {
      acc += hist[c]!;
      if (acc >= p * n) return c;
    }
    return 255;
  };
  const lo = dbmOf(g, q(0.05))! - 3;
  const hi = Math.max(lo + 30, dbmOf(g, q(0.998))! + 3);
  return [Math.round(lo), Math.round(hi)];
}

/** A carrier's frequency from three neighbouring columns of one bin each (its peak at c), by fitting a parabola to
 * their levels: to a small part of a bin at a good SNR. The column's centre if c isn't a peak. */
export function peakHz(g: Geo, row: (c: number) => number, c: number): number {
  const centre = (g.firstBin + c * g.bpc + (g.bpc - 1) / 2) * g.binHz;
  if (g.bpc !== 1) return centre;
  const [a, b, d] = [dbmOf(g, row(c - 1)), dbmOf(g, row(c)), dbmOf(g, row(c + 1))];
  if (a === null || b === null || d === null || b < a || b < d) return centre;
  const den = a - 2 * b + d;
  const off = den === 0 ? 0 : (0.5 * (a - d)) / den;
  return centre + Math.max(-0.5, Math.min(0.5, off)) * g.binHz;
}

/** The Spectrogram panel's settings, kept in this browser (engine/prefs.ts). */
export interface Kept {
  /** 0 mean, 1 peak, 2 floor. */
  stat: number;
  /** The colours' range, dBm (null: automatic). */
  levels: [number, number] | null;
  /** The docked preview: the selected receiver's band rather than the whole. */
  band: boolean;
  /** The docked preview's height, px. */
  h: number;
}

export const KEPT_DEFAULT: Kept = { stat: 1, levels: null, band: false, h: 300 };

/** A stored value checked: each field kept if sound, else its default (undefined: not an object at all). */
export function cleanKept(v: unknown): Kept | undefined {
  if (!v || typeof v !== 'object') return undefined;
  const o = v as Partial<Kept>;
  const lv = o.levels;
  return {
    stat: [0, 1, 2].includes(o.stat as number) ? o.stat! : KEPT_DEFAULT.stat,
    levels: Array.isArray(lv) && lv.length === 2 && lv.every((x) => Number.isFinite(x)) && lv[0]! < lv[1]! ? [lv[0]!, lv[1]!] : null,
    band: typeof o.band === 'boolean' ? o.band : KEPT_DEFAULT.band,
    h: Number.isFinite(o.h) ? Math.max(160, Math.min(900, Math.round(o.h!))) : KEPT_DEFAULT.h,
  };
}
