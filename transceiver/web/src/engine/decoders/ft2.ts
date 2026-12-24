// An FT2 decoder on one receiver: its audio (48 kHz from rxtap) to mono 12 kHz, decoded in windows of 3.75 s in a
// worker of its own (ft2worker.ts). The same as FtInstance (ft.ts) to whoever uses it.
//
// FT2's stations keep to its 3.75 s slots only roughly (Decodium starts an over up to 0.7 s into one), and the decoder
// finds a signal whole wherever in its window it starts, over a span of 1.23 s. Three windows a period, 1.25 s apart,
// so have every start: the first ends 3.0 s into the period, when the stations that started on time have ended, in
// time for an answer in the next; the other two are for the rest. What's heard in two windows is told once.
//
// On a computer fast enough, three more between those: a weak signal gets a second look, slightly different (the
// original, on its 37 windows a period, hears 0.2 dB deeper than one on these six, and 0.25 dB than on three), and a
// station that started late is heard in time to answer it in the next slot.

import { Decimate4, mono } from './decimate';
import { Cutter, type Period } from './periods';
import { newId, KEEP, type FtDecode, type FtInstance, type FtState } from './ft';
import { FT2_SEARCH, FT2_START_MS, PERIOD_MS, type FtMode, type FtSpec } from './spec';
import { loadStation } from '../station';
import * as grids from '../grids';
import { senderOf, stdCall } from '../ftseq';
import { NO_PACE, Pace } from '../pace';

/** What FtInstance is to the rest of the page: an Ft2Instance is one too. */
export type FtLike = Pick<FtInstance, keyof FtInstance>;

export interface Ft2Raw {
  snr: number;
  /** The signal's start in the window, s, less 0.5. */
  dt: number;
  freq: number;
  message: string;
  lowConfidence: boolean;
  ap: number;
}

export interface Ft2State extends FtState {
  /** The depth it decodes at now: less than chosen when that took too long (null: as chosen). */
  reduced: number | null;
}

/** The station being worked: the decoder looks harder for its next message. */
export interface Working {
  hisCall: string;
  /** 0-5, as WSJT-X's nQSOProgress. */
  progress: number;
  rxFreq: number;
}

const P = PERIOD_MS.ft2;
/** Where in a period the windows end, ms: the one an answer waits for, then the rest (in the next period); from EXTRA
 *  on, those only a fast computer decodes. */
export const ENDS_MS = [3000, 4250, 5500, 3625, 4875, 6125] as const;
const EXTRA = 3;
/** Fast: the last window took no longer than this. (Six of them are then under half the time there is, and the
 *  answering window hardly waits.) */
export const FAST_MS = 250;
/** The signal, s. */
const LENGTH_MS = 2520;
/** The same message this near in frequency and time is the same transmission. */
const SAME_HZ = 10;
const SAME_MS = 600;
/** The first window's decodes later than this are too late to answer in the next period: a lower depth, after so
 *  many of them running; the depth chosen tried again after a while. */
export const SLOW_MS = 900;
const SLOW_RUN = 3;
export const RETRY_MS = 600_000;
/** The compound and special calls heard that are kept, the newest first. */
const HASHED = 20;

interface Job {
  kind: number;
  endMs: number;
  dial: number;
  at: number;
  depth: number;
}

let instances = 0;

/** Where ft2.mjs and ft2.wasm are served. */
function base(): string {
  return new URL(`${import.meta.env.BASE_URL}ft2/`, location.href).href;
}

export class Ft2Instance implements FtLike {
  readonly key = `ft2-${++instances}`;
  readonly mode: FtMode = 'ft2';
  private dec = new Decimate4();
  private cutters: Cutter[] = ENDS_MS.map((end, i) => new Cutter(P, 12000, (p) => this.window(i, p, end)));
  private dial: number;
  private st: Ft2State = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false, reduced: null };
  private subs = new Set<() => void>();
  private heard = new Set<(d: FtDecode[], periodMs: number, more?: boolean) => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private w: Worker;
  private jobs = 0;
  /** The window at the decoder, and one waiting for it. */
  private busy: (Job & { id: number }) | null = null;
  private waiting: { job: Job; samples: Float32Array } | null = null;
  /** Compound and special calls (PJ4/K1ABC) heard: most messages have only their hash, and the decoder has to know
   *  whose it is. */
  private hashed: string[] = [];
  private recent: { message: string; freq: number; startMs: number }[] = [];
  private pace = new Pace(P);
  private slow = 0;
  /** What the last window took, ms. */
  private lastMs = Infinity;
  private reducedAt = 0;
  private working: Working | null = null;
  private stopped = false;

  constructor(
    readonly rx: number,
    private spec: FtSpec,
    private readonly dialNow: () => number,
  ) {
    this.dial = dialNow();
    this.w = new Worker(new URL('./ft2worker.ts', import.meta.url), { type: 'module', name: 'ft2-decoder' });
    this.w.addEventListener('message', (e: MessageEvent) => this.message(e.data));
    this.w.addEventListener('error', (e) => this.put({ status: 'error', error: e.message || 'the decoder worker failed' }));
    this.w.postMessage({ type: 'init', base: base() });
  }

  /** A block of the receiver's audio (from rxtap). */
  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (d !== this.dial) {
      // (retuned: neither the windows in hand nor what was heard is of this dial)
      this.dial = d;
      for (const c of this.cutters) c.reset();
      this.waiting = null;
      this.recent = [];
      this.w.postMessage({ type: 'reset' });
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    // (the filter delays the audio a little: its first sample is that much earlier than the stamp says)
    const utc = Number.isFinite(utcMs) ? utcMs - this.dec.delay / 12 : utcMs;
    const now = Date.now();
    // (a cutter's periods start on UTC: given the time later by what its window ends before a period does, each ends there)
    this.cutters.forEach((c, i) => c.push(x, utc - ENDS_MS[i]!, discontinuity, now - ENDS_MS[i]!));
    for (const f of this.audio) f(x, Number.isFinite(utc) ? utc : now);
    const { stamped } = this.cutters[0]!;
    if (stamped !== this.st.stamped) this.put({ stamped });
  }

  setSpec(spec: FtSpec): void {
    const was = this.spec.opts.depth;
    this.spec = spec;
    if (spec.opts.depth === was) return;
    // (another depth's times say nothing of this one's)
    this.pace = new Pace(P);
    this.slow = 0;
    this.put({ pace: NO_PACE, reduced: null });
  }

  /** The QSO in hand (null: none), for the windows from now on. */
  setWorking(w: Working | null): void {
    this.working = w;
  }

  /** How far the current period has got (0–1); NaN before any audio. */
  progress(): number {
    return (this.cutters[0]!.progress() + ENDS_MS[0] / P) % 1;
  }

  clear(): void {
    this.put({ decodes: [] });
  }

  stop(): void {
    this.stopped = true;
    this.w.terminate();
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

  get = (): Ft2State => this.st;

  /** Decodes as they come, by the period their middle is in: each period's at its answering window (none: an empty
   *  list, still told), and (`more`) any another window adds to it. */
  onDecodes(fn: (d: FtDecode[], periodMs: number, more?: boolean) => void): () => void {
    this.heard.add(fn);
    return () => this.heard.delete(fn);
  }

  private put(p: Partial<Ft2State>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  /** The depth to decode at now. */
  private depth(now: number): number {
    if (this.st.reduced !== null && now - this.reducedAt > RETRY_MS) {
      this.slow = 0;
      this.put({ reduced: null });
    }
    return this.st.reduced ?? this.spec.opts.depth;
  }

  private window(kind: number, p: Period, end: number): void {
    if (this.st.status === 'error') return;
    if (kind >= EXTRA && (this.busy || this.lastMs > FAST_MS)) return;
    const endMs = p.startMs + P + end;
    const job: Job = { kind, endMs, dial: this.dial, at: Date.now(), depth: this.depth(Date.now()) };
    if (!this.busy) {
      this.send(job, p.samples);
      return;
    }
    // (behind: the answering window is the one that matters, and a newer one of those more than an older)
    if (kind === 0) {
      if (this.waiting?.job.kind === 0) this.missed(this.waiting.job.endMs);
      this.waiting = { job, samples: p.samples };
    } else this.waiting ??= { job, samples: p.samples };
  }

  private send(job: Job, samples: Float32Array): void {
    const me = loadStation();
    const id = ++this.jobs;
    this.busy = { ...job, id };
    if (job.kind === 0) this.put({ decoding: job.endMs - ENDS_MS[0] });
    const w = this.working;
    // (his is sent as a hash too when it's mine that's a special one)
    const hashCalls = w && !(stdCall(w.hisCall) && stdCall(me.call)) ? [w.hisCall, ...this.hashed] : this.hashed;
    const opts = {
      time: job.endMs,
      depth: job.depth,
      freqLow: FT2_SEARCH[0],
      freqHigh: FT2_SEARCH[1],
      ...(me.call ? { myCall: me.call } : {}),
      ...(hashCalls.length ? { hashCalls } : {}),
      ...(w ? { hisCall: w.hisCall, qsoProgress: w.progress, rxFreq: w.rxFreq } : {}),
    };
    this.w.postMessage({ type: 'decode', job: id, samples, opts }, [samples.buffer]);
  }

  private missed(endMs: number): void {
    this.pace.dropped(endMs - ENDS_MS[0]);
    this.put({ pace: this.pace.get() });
  }

  private message(m: { type: string; job?: number; message?: string; decodes?: Ft2Raw[]; ms?: number }): void {
    if (this.stopped) return;
    if (m.type === 'ready') this.put({ status: 'ready' });
    else if (m.type === 'error') this.put({ status: 'error', error: m.message });
    else if ((m.type === 'result' || m.type === 'failed') && this.busy?.id === m.job) {
      const job = this.busy!;
      this.busy = null;
      if (m.type === 'failed') this.put({ status: 'error', error: m.message, decoding: null });
      // (heard on the dial it was on then: a retune since is none of its business)
      else this.done(job, m.decodes ?? [], m.ms ?? 0);
      const next = this.waiting;
      this.waiting = null;
      if (next && m.type === 'result') this.send(next.job, next.samples);
    }
  }

  private done(job: Job, raw: Ft2Raw[], ms: number): void {
    const windowMs = job.endMs - P;
    this.lastMs = ms;
    if (job.dial === this.dial) this.recent = this.recent.filter((r) => r.startMs > windowMs - 2 * P);
    const by = new Map<number, FtDecode[]>();
    const main = job.endMs - ENDS_MS[0];
    if (job.kind === 0) by.set(main, []);
    for (const r of raw) {
      const startMs = windowMs + (r.dt + 0.5) * 1000;
      if (this.recent.some((x) => x.message === r.message && Math.abs(x.freq - r.freq) <= SAME_HZ && Math.abs(x.startMs - startMs) <= SAME_MS)) continue;
      if (job.dial === this.dial) this.recent.push({ message: r.message, freq: r.freq, startMs });
      const periodMs = Math.floor((startMs + LENGTH_MS / 2) / P) * P;
      const d: FtDecode = {
        id: newId(),
        periodMs,
        mode: 'ft2',
        dialHz: job.dial,
        snr: r.snr,
        // (from where a signal starts by the clock, as FT8's and FT4's)
        dt: Math.round((startMs - periodMs - FT2_START_MS) / 10) / 100,
        freq: r.freq,
        message: r.message,
        lowConfidence: r.lowConfidence,
        ap: r.ap,
      };
      by.set(periodMs, [...(by.get(periodMs) ?? []), d]);
    }
    const got = [...by.values()].flat();
    const all = got.length ? this.st.decodes.concat(got) : this.st.decodes;
    const took = Date.now() - job.at;
    if (job.kind === 0) {
      this.pace.took(main, took);
      this.keepUp(job, took);
    }
    this.put({
      decodes: all.length > KEEP ? all.slice(all.length - KEEP) : all,
      ...(job.kind === 0 ? { last: { periodMs: main, count: by.get(main)!.length, ms }, decoding: null } : {}),
      // (what the later windows add to the period counts as the period's)
      ...(job.kind !== 0 && this.st.last && by.has(this.st.last.periodMs) ? { last: { ...this.st.last, count: this.st.last.count + by.get(this.st.last.periodMs)!.length } } : {}),
      status: 'ready',
      pace: this.pace.get(),
    });
    for (const d of got) {
      const x = senderOf(d.message);
      if (x.grid) grids.learn(x.call, x.grid);
      if (x.call.length > 2 && x.call !== '...' && !d.lowConfidence && !stdCall(x.call)) this.hashed = [x.call, ...this.hashed.filter((c) => c !== x.call)].slice(0, HASHED);
    }
    for (const [periodMs, ds] of [...by].sort((a, b) => a[0] - b[0])) for (const f of this.heard) f(ds, periodMs, periodMs !== main || job.kind !== 0);
  }

  /** Too slow to answer in the next period, a few times running: a depth less. */
  private keepUp(job: Job, took: number): void {
    if (job.depth !== (this.st.reduced ?? this.spec.opts.depth)) return;
    this.slow = took > SLOW_MS ? this.slow + 1 : 0;
    if (this.slow < SLOW_RUN || job.depth <= 1) return;
    this.slow = 0;
    this.reducedAt = Date.now();
    this.pace = new Pace(P);
    this.put({ reduced: job.depth - 1 });
  }
}
