// An FT8 / FT4 decoder on one receiver: its audio (48 kHz from rxtap) to mono 12 kHz, cut into periods on UTC, each
// decoded in the worker pool; the decodes kept (the last 5,000) for its window, which reads them through subscribe.

import { Decimate4, mono } from './decimate';
import { Cutter, hhmmss, type Period } from './periods';
import * as pool from './ftpool';
import { OPERATE_AT, PERIOD_MS, SEARCH, type FtSpec, type FtMode } from './spec';
import { loadStation } from '../station';
import * as grids from '../grids';
import { senderOf } from '../ftseq';
import { NO_PACE, Pace, type PaceState } from '../pace';

export interface FtDecode {
  /** In order of arrival (a React key). */
  id: number;
  /** The period's start, ms since the epoch. */
  periodMs: number;
  mode: FtMode;
  snr: number;
  dt: number;
  /** Audio frequency, Hz above the dial. */
  freq: number;
  /** The dial it was heard on, Hz. */
  dialHz: number;
  message: string;
  lowConfidence: boolean;
  ap: number;
  /** A JTTY message in FT's shape (engine/jttyqsos.ts): `message` its structure, `shown` its own text. */
  jtty?: true;
  /** An RTTY over in FT's shape (engine/rttyqsos.ts), the same way. */
  rtty?: true;
  /** A PSK over in FT's shape (engine/pskband.ts), the same way. */
  psk?: true;
  /** A JS8 message in FT's shape (engine/js8qsos.ts), the same way. */
  js8?: true;
  shown?: string;
}

export interface FtState {
  /** The decoder: loading, ready, or failed (with why). */
  status: 'loading' | 'ready' | 'error';
  error?: string;
  decodes: FtDecode[];
  /** The last period decoded: its start, how many decodes, how long it took (ms). */
  last: { periodMs: number; count: number; ms: number } | null;
  /** A period is being decoded (its start), or null. */
  decoding: number | null;
  /** Whether it keeps up with the periods. */
  pace: PaceState;
  /** Times from the server's stamps (false: the browser's clock). */
  stamped: boolean;
}

export const KEEP = 5000;
let nextId = 0;
/** A decode's id: one series for every decoder (and the skimmer), so lists of several can be put together. */
export const newId = (): number => ++nextId;
let instances = 0;

export class FtInstance {
  readonly key = `ft${++instances}`;
  private spec: FtSpec;
  private dec = new Decimate4();
  private cutter: Cutter;
  private dial: number;
  private st: FtState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
  private subs = new Set<() => void>();
  private heard = new Set<(d: FtDecode[], periodMs: number) => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private offPool: () => void;
  private stopped = false;
  private pace: Pace;

  constructor(
    readonly rx: number,
    spec: FtSpec,
    private readonly dialNow: () => number,
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.cutter = this.newCutter();
    this.pace = new Pace(PERIOD_MS[spec.opts.mode]);
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
  }

  get mode(): FtMode {
    return this.spec.opts.mode;
  }

  /** A block of the receiver's audio (from rxtap). */
  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (d !== this.dial) {
      // (retuned: the period in hand is no longer one signal)
      this.dial = d;
      this.cutter.reset();
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    // (the filter delays the audio a little: its first sample is that much earlier than the stamp says)
    const utc = Number.isFinite(utcMs) ? utcMs - (this.dec.delay / 12) : utcMs;
    this.cutter.push(x, utc, discontinuity, Date.now());
    for (const f of this.audio) f(x, Number.isFinite(utc) ? utc : Date.now());
    if (this.cutter.stamped !== this.st.stamped) this.put({ stamped: this.cutter.stamped });
  }

  setSpec(spec: FtSpec): void {
    const was = this.spec.opts;
    this.spec = spec;
    if (spec.opts.mode !== was.mode) this.cutter = this.newCutter();
    if (spec.opts.mode !== was.mode || spec.opts.depth !== was.depth) {
      // (another depth's times say nothing of this one's)
      this.pace = new Pace(PERIOD_MS[spec.opts.mode]);
      this.put({ pace: NO_PACE });
    }
  }

  /** How far the current period has got (0–1); NaN before any audio. */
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

  /** The audio it decodes as it comes (mono, 12 kHz, with the UTC of its first sample, ms): for a waterfall. */
  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void {
    this.audio.add(fn);
    return () => this.audio.delete(fn);
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): FtState => this.st;

  /** Each period's decodes as they come (in the decoder's order; none: an empty list, still told). */
  onDecodes(fn: (d: FtDecode[], periodMs: number) => void): () => void {
    this.heard.add(fn);
    return () => this.heard.delete(fn);
  }

  private newCutter(): Cutter {
    const m = this.spec.opts.mode;
    return new Cutter(PERIOD_MS[m], 12000, (p) => this.period(p), OPERATE_AT[m]);
  }

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready') this.put({ status: 'ready' });
  }

  private put(p: Partial<FtState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  private period(p: Period): void {
    const mode = this.spec.opts.mode;
    const dial = this.dial;
    const me = loadStation();
    const opts = {
      depth: this.spec.opts.depth,
      freqLow: SEARCH[0],
      freqHigh: SEARCH[1],
      ...(me.call ? { myCall: me.call } : {}),
    };
    this.put({ decoding: p.startMs });
    const pace = this.pace;
    const at = Date.now();
    pool.decode(this.key, { mode, dial, utc: hhmmss(p.startMs), samples: p.samples, opts }).then(
      (r) => {
        if (this.stopped) return;
        const got: FtDecode[] = r.decodes.map((d) => ({ id: newId(), periodMs: p.startMs, mode, dialHz: dial, ...d }));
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
        for (const d of got) {
          const x = senderOf(d.message);
          if (x.grid) grids.learn(x.call, x.grid);
        }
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
