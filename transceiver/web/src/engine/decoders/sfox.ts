// SuperFox, the other DXpedition mode of WSJT-X's Fox: one signal 1.5 kHz wide (750 to 2250 Hz) in the even periods, with a
// message to up to nine hounds at once. Each receiver whose FT8 decoder has Hound on has one of these beside it, on the
// same audio: a period read in a worker (sfoxworker.ts), its messages in FT's shape, so they're listed, answered and
// logged as an ordinary Fox's are. A hound's own calls to it are ordinary FT8.

import { Decimate4, mono } from './decimate';
import { newId, type FtDecode } from './ft';
import * as host from './host';
import { Cutter, type Period } from './periods';
import type { Frame } from './sfoxmod';
import * as reporting from '../reporting';
import * as rxtap from '../rxtap';

/** A line of a SuperFox's: what it is, and the Fox's call ("<...>": not known yet). */
export type FoxDecode = FtDecode & { sfox: 'cq' | 'hound' | 'text'; fox: string };

export interface FoxState {
  /** Why it can't decode (its module not there, its worker failed); '': it can. */
  error: string;
  decodes: FoxDecode[];
  /** The last SuperFox heard. */
  last: { periodMs: number; fox: string; snr: number } | null;
}

const PERIOD_MS = 15_000;
/** A period goes to the decoder this far into it, as WSJT-X's (14.4 s: the signal is over at 13.5 s, and may be late). */
const DECODE_AT = 172_800;
const KEEP = 2000;

// ------------------------------------------------------------------------------------------------ the worker

type Reply = { resolve: (f: Frame | null) => void; reject: (e: Error) => void };
type Job = { key: string; x: Float32Array; calls: string[] };
let worker: Worker | null = null;
let ready = false;
let failed = '';
let ids = 0;
const replies = new Map<number, Reply>();
/** Periods from before the module was in. */
let waiting: { id: number; job: Job }[] = [];
const watchers = new Set<() => void>();

function fail(message: string): void {
  failed = message;
  for (const r of replies.values()) r.reject(new Error(message));
  replies.clear();
  waiting = [];
  for (const f of watchers) f();
}

function start(): void {
  if (worker || failed) return;
  try {
    worker = new Worker(new URL('./sfoxworker.ts', import.meta.url), { type: 'module', name: 'superfox-decoder' });
  } catch (e) {
    return fail((e as Error).message);
  }
  worker.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; id?: number; frame?: Frame | null; message?: string };
    if (m.type === 'ready') {
      ready = true;
      for (const w of waiting) send(w.id, w.job);
      waiting = [];
    } else if (m.type === 'error') fail(m.message ?? 'unknown');
    else if (m.id !== undefined) {
      const r = replies.get(m.id);
      replies.delete(m.id);
      if (m.type === 'done') r?.resolve(m.frame ?? null);
      else r?.reject(new Error(m.message));
    }
  });
  worker.addEventListener('error', (e) => fail(e.message || 'its worker failed'));
  worker.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}sfox/`, location.href).href });
}

function send(id: number, j: Job): void {
  worker?.postMessage({ type: 'decode', id, ...j }, [j.x.buffer]);
}

function decode(job: Job): Promise<Frame | null> {
  if (failed) return Promise.reject(new Error(failed));
  return new Promise((resolve, reject) => {
    const id = ++ids;
    replies.set(id, { resolve, reject });
    if (ready) send(id, job);
    else waiting = [{ id, job }]; // (still loading after a period: only the last is worth having)
  });
}

// ------------------------------------------------------------------------------------------------ a receiver's

let made = 0;

export class SfoxDecoder {
  private readonly key = `sfox${++made}`;
  private dec = new Decimate4();
  private cutter = new Cutter(PERIOD_MS, 12000, (p) => this.period(p), DECODE_AT);
  private dial = NaN;
  private off: (() => void) | null = null;
  private st: FoxState = { error: failed, decodes: [], last: null };

  constructor(
    readonly rx: number,
    private readonly env: {
      dialHz: () => number;
      /** Calls a hash may stand for: mine, and the one being called. */
      calls: () => string[];
      /** A period's lines, as they come. */
      heard: (d: FoxDecode[], periodMs: number) => void;
      changed: () => void;
    },
  ) {}

  get = (): FoxState => this.st;

  /** Listening (Hound on), or not; what was heard is kept. */
  listen(on: boolean): void {
    if (on === !!this.off) return;
    if (!on) {
      this.off!();
      this.off = null;
      worker?.postMessage({ type: 'drop', key: this.key });
      return;
    }
    start();
    const watch = () => this.put({ error: failed });
    watchers.add(watch);
    this.st = { ...this.st, error: failed };
    this.dec.reset();
    this.cutter.reset();
    const offTap = rxtap.listen(this.rx, (data, channels, _rate, disc, utc) => this.feed(data, channels, utc, disc));
    this.off = () => {
      watchers.delete(watch);
      offTap();
    };
  }

  clear(): void {
    this.put({ decodes: [] });
  }

  private put(p: Partial<FoxState>): void {
    this.st = { ...this.st, ...p };
    this.env.changed();
  }

  private feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    const d = this.env.dialHz();
    if (d !== this.dial) {
      // (retuned: the period in hand is no longer one signal)
      this.dial = d;
      this.cutter.reset();
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    this.cutter.push(x, Number.isFinite(utcMs) ? utcMs - this.dec.delay / 12 : utcMs, discontinuity, Date.now());
  }

  private period(p: Period): void {
    // (a Fox sends in the even periods only)
    if (p.startMs % (2 * PERIOD_MS) !== 0) return;
    const dialHz = this.dial;
    const listening = this.off;
    decode({ key: this.key, x: p.samples, calls: this.env.calls() }).then(
      (f) => {
        if (!f || !listening || this.off !== listening) return;
        const line = { periodMs: p.startMs, mode: 'ft8' as const, snr: f.snr, dt: f.dt, freq: f.freq, dialHz, lowConfidence: false, ap: 0, fox: f.fox };
        const got: FoxDecode[] = f.messages.map((m) => ({ ...line, id: newId(), message: m.text, sfox: m.kind }));
        this.put({ decodes: this.st.decodes.concat(got).slice(-KEEP), last: { periodMs: p.startMs, fox: f.fox, snr: f.snr }, error: '' });
        this.report(got, dialHz, p.startMs);
        this.env.heard(got, p.startMs);
      },
      (e: Error) => {
        if (listening && this.off === listening) this.put({ error: e.message });
      },
    );
  }

  /** To the server, as the FT8 decoder's cycles are: a SuperFox is spotted, as WSJT-X does (an ordinary Fox isn't). */
  private report(d: FoxDecode[], dialHz: number, periodMs: number): void {
    if (!d.length) return;
    reporting.cycle({
      mode: 'FT8',
      receiverId: this.rx,
      dialHz,
      periodMs,
      ft: d.map((x) => ({ snr: x.snr, dt: x.dt, freq: x.freq, message: x.message, lowConfidence: false })),
      wspr: [],
      ...host.choice(this.rx),
    });
  }
}

/** The decoder's decodes with a SuperFox's among them, by period (its own first). */
export function withFox(ft: FtDecode[], fox: readonly FoxDecode[] | undefined): FtDecode[] {
  if (!fox?.length) return ft;
  const out: FtDecode[] = [];
  let j = 0;
  for (const d of ft) {
    while (j < fox.length && fox[j]!.periodMs <= d.periodMs) out.push(fox[j++]!);
    out.push(d);
  }
  return out.concat(fox.slice(j));
}
