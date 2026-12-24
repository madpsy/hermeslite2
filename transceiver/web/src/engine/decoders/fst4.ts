// The FST4 and FST4W decoders on one receiver, each its audio (48 kHz from rxtap) to mono 12 kHz, cut into periods on
// UTC, each decoded at WSJT-X's point in a worker of its own (fst4pool.ts); the decodes kept (the last 5,000) for its
// window, which reads them through subscribe. An FST4 decoder shows and tells its decodes as an FT8 one does (ft.ts),
// so the FT window, its QSOs and everything else that follows a decoder follow it too.

import { Decimate4, mono } from './decimate';
import { KEEP, newId, type FtDecode, type FtState } from './ft';
import { Behind, Fst4Runner } from './fst4pool';
import type { Fst4Ask, Fst4Raw } from './fst4wasm';
import { Cutter, type Period } from './periods';
import { fst4Period, fst4Search, fst4wDecodeAt, FST4W_RX_HZ, FST4W_TOL_HZ, isFst4, OPERATE_AT, PERIOD_MS, type Fst4Mode, type Fst4wPeriod, type Fst4wSpec, type FtSpec } from './spec';
import { loadStation } from '../station';
import * as grids from '../grids';
import { senderOf } from '../ftseq';
import { NO_PACE, Pace } from '../pace';

/** FtState, whatever its decodes are. */
export type State<D> = Omit<FtState, 'decodes'> & { decodes: D[] };

type MakeRunner = (told: (error: string | null) => void) => Fst4Runner;

abstract class Decoding<D> {
  private dec = new Decimate4();
  private cutter: Cutter;
  /** What came after the decode point last period (decoded with the next one, see `keepTail`). */
  private tail: Float32Array;
  protected dial: number;
  private st: State<D> = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
  private subs = new Set<() => void>();
  private heard = new Set<(d: D[], periodMs: number) => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private stopped = false;
  private pace: Pace;
  private run: Fst4Runner;

  protected constructor(
    readonly rx: number,
    private readonly dialNow: () => number,
    private periodMs: number,
    private useSamples: number,
    runner?: MakeRunner,
  ) {
    this.dial = dialNow();
    this.cutter = this.newCutter();
    this.tail = this.newTail();
    this.pace = new Pace(periodMs);
    const told = (error: string | null) => this.put(error === null ? { status: 'ready' } : { status: 'error', error });
    this.run = runner ? runner(told) : new Fst4Runner(told);
  }

  /** What to ask of the decoder now. */
  protected abstract ask(): Fst4Ask;
  /** Its decodes, as this kind keeps them. */
  protected abstract made(raw: Fst4Raw[], periodMs: number, dialHz: number, ask: Fst4Ask): D[];

  /** A block of the receiver's audio (from rxtap). */
  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (d !== this.dial) {
      // (retuned: the period in hand is no longer one signal)
      this.dial = d;
      this.cutter.reset();
      this.tail.fill(0);
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    // (the filter delays the audio a little: its first sample is that much earlier than the stamp says)
    const utc = Number.isFinite(utcMs) ? utcMs - this.dec.delay / 12 : utcMs;
    this.cutter.push(x, utc, discontinuity, Date.now());
    this.keepTail(x);
    for (const f of this.audio) f(x, Number.isFinite(utc) ? utc : Date.now());
    if (this.cutter.stamped !== this.st.stamped) this.put({ stamped: this.cutter.stamped });
  }

  /** The options changed: another period (cut afresh), or another depth (whose times say nothing of this one's). */
  protected reset(periodMs: number, use: number): void {
    if (periodMs !== this.periodMs) {
      this.periodMs = periodMs;
      this.useSamples = use;
      this.cutter = this.newCutter();
      this.tail = this.newTail();
    }
    this.pace = new Pace(periodMs);
    this.put({ pace: NO_PACE });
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
    this.run.stop();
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

  get = (): State<D> => this.st;

  /** Each period's decodes as they come (in the decoder's order; none: an empty list, still told). */
  onDecodes(fn: (d: D[], periodMs: number) => void): () => void {
    this.heard.add(fn);
    return () => this.heard.delete(fn);
  }

  private newCutter(): Cutter {
    return new Cutter(this.periodMs, 12000, (p) => this.period(p), this.useSamples);
  }

  private newTail(): Float32Array {
    return new Float32Array(this.periodMs * 12 - this.useSamples);
  }

  /** A block's samples after the decode point kept, for the next period's end: as in WSJT-X, whose buffer still has
   *  them there. The decoders take the noise from the whole period: with silence at its end, SNRs come out high (by
   *  1.3 dB at 15 s). */
  private keepTail(x: Float32Array): void {
    const n = this.periodMs * 12;
    const end = Math.round(this.cutter.progress() * n);
    for (let i = 0; i < x.length; i++) {
      const at = ((end - x.length + i) % n + n) % n - this.useSamples;
      if (at >= 0) this.tail[at] = x[i]!;
    }
  }

  private put(p: Partial<State<D>>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  private period(p: Period): void {
    const dial = this.dial;
    const ask = this.ask();
    p.samples.set(this.tail, this.useSamples);
    this.put({ decoding: p.startMs });
    const pace = this.pace;
    const at = Date.now();
    this.run.decode(ask, p.samples).then(
      (r) => {
        if (this.stopped) return;
        const got = this.made(r.decodes, p.startMs, dial, ask);
        const all = this.st.decodes.concat(got);
        pace.took(p.startMs, Date.now() - at);
        this.put({
          decodes: all.length > KEEP ? all.slice(all.length - KEEP) : all,
          last: { periodMs: p.startMs, count: got.length, ms: r.ms },
          decoding: this.st.decoding === p.startMs ? null : this.st.decoding,
          status: 'ready',
          ...(pace === this.pace ? { pace: pace.get() } : {}),
        });
        for (const f of this.heard) f(got, p.startMs);
      },
      (e: Error) => {
        if (this.stopped) return;
        if (e instanceof Behind) {
          pace.dropped(p.startMs);
          if (pace === this.pace) this.put({ pace: pace.get() });
        } else this.put({ status: 'error', error: e.message, decoding: null });
      },
    );
  }
}

/** What the QSO in hand tells an FST4 decoder: where it listens first (Hz), how far it has got (0: calling CQ, to 5:
 *  73), and with whom ('': nobody). */
export interface Aim {
  rxHz: number;
  progress: number;
  dxCall: string;
}

export class Fst4Instance extends Decoding<FtDecode> {
  private aimed: Aim = { rxHz: 1000, progress: 0, dxCall: '' };

  constructor(
    rx: number,
    private spec: FtSpec,
    dialNow: () => number,
    runner?: MakeRunner,
  ) {
    super(rx, dialNow, PERIOD_MS[spec.opts.mode], OPERATE_AT[spec.opts.mode], runner);
  }

  get mode(): Fst4Mode {
    const m = this.spec.opts.mode;
    return isFst4(m) ? m : 'fst4-60';
  }

  setSpec(spec: FtSpec): void {
    const was = this.spec.opts;
    this.spec = spec;
    if (spec.opts.mode !== was.mode || spec.opts.depth !== was.depth) this.reset(PERIOD_MS[spec.opts.mode], OPERATE_AT[spec.opts.mode]);
  }

  aim(a: Aim): void {
    this.aimed = a;
  }

  protected ask(): Fst4Ask {
    const [lo, hi] = fst4Search(this.mode, this.aimed.rxHz);
    return { kind: 'fst4', period: fst4Period(this.mode), depth: this.spec.opts.depth, lo, hi, rx: this.aimed.rxHz, progress: this.aimed.progress, mine: loadStation().call, theirs: this.aimed.dxCall };
  }

  protected made(raw: Fst4Raw[], periodMs: number, dialHz: number): FtDecode[] {
    const got = raw.map((d) => ({
      id: newId(),
      periodMs,
      mode: this.mode,
      dialHz,
      snr: d.snr,
      dt: d.dt,
      freq: d.freq,
      message: d.message,
      // (as WSJT-X marks it: every decode that took a priori knowledge)
      lowConfidence: d.ap !== 0,
      ap: d.ap,
    }));
    // (each sender's locator, for every decoder's distances)
    for (const d of got) {
      const x = senderOf(d.message);
      if (x.grid) grids.learn(x.call, x.grid);
    }
    return got;
  }
}

export interface Fst4wDecode {
  /** In order of arrival (a React key). */
  id: number;
  /** The period's start, ms since the epoch, and its length, s. */
  periodMs: number;
  period: Fst4wPeriod;
  snr: number;
  dt: number;
  /** The signal's lowest tone, Hz above the dial, and the dial it was heard on, Hz. */
  freq: number;
  dialHz: number;
  message: string;
  /** "<...>": a message with a call's hash not known yet. */
  call: string;
  /** Empty for a compound call's message; six characters for one with a hashed call. */
  grid: string;
  /** null: that message has none. */
  dbm: number | null;
}

/** An FST4W message's parts: "K1ABC FN42 37", "PJ4/K1ABC 37", "<PJ4/K1ABC> FK52UD". */
export function fst4wParts(message: string): { call: string; grid: string; dbm: number | null } {
  const [call = '', b = '', c] = message.trim().split(/\s+/);
  if (c !== undefined) return { call, grid: b, dbm: Number(c) };
  return /^\d+$/.test(b) ? { call, grid: '', dbm: Number(b) } : { call, grid: b, dbm: null };
}

export class Fst4wInstance extends Decoding<Fst4wDecode> {
  constructor(
    rx: number,
    private spec: Fst4wSpec,
    dialNow: () => number,
    runner?: MakeRunner,
  ) {
    super(rx, dialNow, spec.opts.period * 1000, fst4wDecodeAt(spec.opts.period), runner);
  }

  setSpec(spec: Fst4wSpec): void {
    const was = this.spec.opts;
    this.spec = spec;
    if (spec.opts.period !== was.period || spec.opts.depth !== was.depth) this.reset(spec.opts.period * 1000, fst4wDecodeAt(spec.opts.period));
  }

  protected ask(): Fst4Ask {
    return { kind: 'fst4w', period: this.spec.opts.period, depth: this.spec.opts.depth, rx: FST4W_RX_HZ, tol: FST4W_TOL_HZ, mine: loadStation().call };
  }

  protected made(raw: Fst4Raw[], periodMs: number, dialHz: number, ask: Fst4Ask): Fst4wDecode[] {
    const got = raw.map((d) => ({ id: newId(), periodMs, period: ask.period as Fst4wPeriod, snr: d.snr, dt: d.dt, freq: d.freq, dialHz, message: d.message, ...fst4wParts(d.message) }));
    for (const d of got) if (d.grid && !d.call.includes('.')) grids.learn(d.call.replace(/[<>]/g, ''), d.grid);
    return got;
  }
}
