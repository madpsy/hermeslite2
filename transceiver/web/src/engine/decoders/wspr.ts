// A WSPR decoder on one receiver: its audio (48 kHz from rxtap) to mono 12 kHz, cut into two-minute periods on UTC
// (from each even minute), each decoded at WSJT-X's point (114 s) by wsprd in its worker; the decodes kept (the last
// 5,000) for its window, which reads them through subscribe.

import { Decimate4, mono } from './decimate';
import { Cutter, type Period } from './periods';
import * as pool from './wsprpool';
import { WSPR_DECODE_AT, WSPR_PERIOD_MS, type WsprSpec } from './spec';
import * as grids from '../grids';
import { NO_PACE, Pace, type PaceState } from '../pace';

export interface WsprDecode {
  /** In order of arrival (a React key). */
  id: number;
  /** The period's start, ms since the epoch. */
  periodMs: number;
  snr: number;
  dt: number;
  /** The signal's frequency, MHz (the dial and its audio frequency). */
  freqMhz: number;
  drift: number;
  /** The dial it was heard on, Hz. */
  dialHz: number;
  message: string;
  /** "<...>": a type 3 message whose call's hash isn't known yet. */
  call: string;
  grid: string;
  dbm: number;
  /** As wsprd writes it to ALL_WSPR.TXT (what the server reports from). */
  line?: string;
}

export interface WsprState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  decodes: WsprDecode[];
  last: { periodMs: number; count: number; ms: number } | null;
  decoding: number | null;
  /** Whether it keeps up with the periods. */
  pace: PaceState;
  stamped: boolean;
}

export const KEEP = 5000;
let nextId = 0;
/** A decode's id: one series for every decoder (and the skimmer), so lists of several can be put together. */
export const newId = (): number => ++nextId;
let instances = 0;

/** wsprd's options for WSJT-X's depths: 1 quick, two passes, no block detection (-qB); 2 three passes with block
 * detection and OSD (-C 500 -o 4); 3 that and more candidates (-d). */
export function depthOpts(depth: number): object {
  if (depth <= 1) return { quick: true, blockDemod: false };
  return depth >= 3 ? { cycles: 500, osdDepth: 4, deep: true } : { cycles: 500, osdDepth: 4 };
}

/** A period's start as wsprd takes it: YYMMDD and HHMM (UTC). */
export function dateTime(ms: number): { date: string; time: string } {
  const iso = new Date(ms).toISOString();
  return { date: iso.slice(2, 4) + iso.slice(5, 7) + iso.slice(8, 10), time: iso.slice(11, 13) + iso.slice(14, 16) };
}

export class WsprInstance {
  readonly key = `wspr${++instances}`;
  readonly kind = 'wspr';
  private spec: WsprSpec;
  private dec = new Decimate4();
  private cutter: Cutter;
  private dial: number;
  private st: WsprState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
  private subs = new Set<() => void>();
  private heard = new Set<(d: WsprDecode[], periodMs: number) => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private offPool: () => void;
  private stopped = false;
  private pace = new Pace(WSPR_PERIOD_MS);

  constructor(
    readonly rx: number,
    spec: WsprSpec,
    private readonly dialNow: () => number,
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.cutter = new Cutter(WSPR_PERIOD_MS, 12000, (p) => this.period(p), WSPR_DECODE_AT);
    this.offPool = pool.onPoolState(() => this.poolChanged());
    pool.warm();
    this.poolChanged();
  }

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (d !== this.dial) {
      this.dial = d;
      this.cutter.reset();
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    const utc = Number.isFinite(utcMs) ? utcMs - this.dec.delay / 12 : utcMs;
    this.cutter.push(x, utc, discontinuity, Date.now());
    for (const f of this.audio) f(x, Number.isFinite(utc) ? utc : Date.now());
    if (this.cutter.stamped !== this.st.stamped) this.put({ stamped: this.cutter.stamped });
  }

  setSpec(spec: WsprSpec): void {
    const was = this.spec.opts.depth;
    this.spec = spec;
    if (spec.opts.depth !== was) {
      // (another depth's times say nothing of this one's)
      this.pace = new Pace(WSPR_PERIOD_MS);
      this.put({ pace: NO_PACE });
    }
  }

  progress(): number {
    return this.cutter.progress();
  }

  clear(): void {
    this.put({ decodes: [] });
  }

  stop(): void {
    this.stopped = true;
    this.offPool();
    pool.drop(this.key);
    this.subs.clear();
    this.heard.clear();
    this.audio.clear();
  }

  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void {
    this.audio.add(fn);
    return () => this.audio.delete(fn);
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): WsprState => this.st;

  /** Each period's decodes as they come (none: an empty list, still told). */
  onDecodes(fn: (d: WsprDecode[], periodMs: number) => void): () => void {
    this.heard.add(fn);
    return () => this.heard.delete(fn);
  }

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready') this.put({ status: 'ready' });
  }

  private put(p: Partial<WsprState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  private period(p: Period): void {
    const dial = this.dial;
    this.put({ decoding: p.startMs });
    const pace = this.pace;
    const at = Date.now();
    pool.decode(this.key, { dial, ...dateTime(p.startMs), samples: p.samples, opts: depthOpts(this.spec.opts.depth) }).then(
      (r) => {
        if (this.stopped) return;
        const got: WsprDecode[] = r.decodes.map((d) => ({
          id: newId(),
          periodMs: p.startMs,
          snr: Math.round(d.snr),
          dt: d.dt,
          freqMhz: d.freq,
          drift: d.drift,
          dialHz: dial,
          message: d.message,
          call: d.callsign,
          grid: d.grid,
          dbm: d.power,
          line: d.allWsprLine,
        }));
        const all = this.st.decodes.concat(got);
        pace.took(p.startMs, Date.now() - at);
        this.put({
          decodes: all.length > KEEP ? all.slice(all.length - KEEP) : all,
          last: { periodMs: p.startMs, count: got.length, ms: r.ms },
          decoding: this.st.decoding === p.startMs ? null : this.st.decoding,
          status: 'ready',
          ...(pace === this.pace ? { pace: pace.get() } : {}),
        });
        // (each sender's locator, for every decoder's distances)
        for (const d of got) if (d.grid && d.call && !d.call.includes('.')) grids.learn(d.call.replace(/[<>]/g, ''), d.grid);
        for (const f of this.heard) f(got, p.startMs);
      },
      (e: Error) => {
        if (this.stopped) return;
        if (e instanceof pool.Behind) {
          pace.dropped(p.startMs);
          if (pace === this.pace) this.put({ pace: pace.get() });
        } else this.put({ status: 'error', error: e.message, decoding: null });
      },
    );
  }
}
