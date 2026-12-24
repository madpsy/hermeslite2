// The skimmer's workers (worker.ts): threads of its own, so it never waits in front of the operator's decoders. Every
// band's FT8 ends in the same moment, so which channels share a worker is what decides how soon the last is done: a
// channel stays on its worker (its decoder carries what it has heard), each worker given its share by the decoding
// times measured, and one is moved, between its periods, only when that makes the busiest a good deal less so.

import type { FromCore, ToCore } from './core';
import { MODE, type SkimMode } from './modes';

export interface PoolChan {
  id: number;
  mode: SkimMode;
  dial: number;
  opts: object;
}

export interface Port {
  post(m: ToCore, transfer?: Transferable[]): void;
  close(): void;
}
/** Makes a worker: what it says goes to `on`; `fail`: it died. */
export type MakePort = (on: (m: FromCore) => void, fail: (why: string) => void) => Port;

interface W {
  port: Port;
  chans: Map<number, PoolChan>;
}

/** Decoding times before any is measured, ms. */
const GUESS: Record<SkimMode, number> = { ft8: 300, ft4: 100, ft2: 100, js8: 300, wspr: 300 };
/** The busiest worker is to lose this much of its load for a move to be worth it. */
const GAIN = 0.2;

export class SkimPool {
  private ws: W[] = [];
  /** Each channel's decoding time, ms (smoothed): kept when it's gone, for its return. */
  private ms = new Map<number, number>();

  constructor(
    private readonly make: MakePort,
    private readonly on: (m: FromCore) => void,
    private readonly onFail: (why: string) => void,
    private readonly now: () => number = () => Date.now(),
  ) {}

  get threads(): number {
    return this.ws.length;
  }

  /** How busy a channel keeps a worker: its decoding time over its period. */
  private cost(c: PoolChan): number {
    return (this.ms.get(c.id) ?? GUESS[c.mode]) / MODE[c.mode].periodMs;
  }
  private load(w: W): number {
    let s = 0;
    for (const c of w.chans.values()) s += this.cost(c);
    return s;
  }

  /** How busy the busiest worker is (1: all the time). */
  busiest(): number {
    return this.ws.reduce((m, w) => Math.max(m, this.load(w)), 0);
  }

  where(id: number): number {
    return this.ws.findIndex((w) => w.chans.has(id));
  }

  /** The channels it's to have, on this many threads (no more than it has channels). */
  set(chans: PoolChan[], threads: number): void {
    const want = new Map(chans.map((c) => [c.id, c]));
    for (const w of this.ws) {
      for (const [id, c] of w.chans) {
        const n = want.get(id);
        if (n && n.mode === c.mode && n.dial === c.dial) {
          if (JSON.stringify(n.opts) !== JSON.stringify(c.opts)) w.port.post({ type: 'opts', id, opts: n.opts });
          w.chans.set(id, n);
          want.delete(id);
        } else {
          w.chans.delete(id);
          w.port.post({ type: 'close', id });
        }
      }
    }
    const n = Math.max(0, Math.min(threads, chans.length));
    // (fewer: the last ones go, their channels to the others)
    while (this.ws.length > n) {
      const w = this.ws.pop()!;
      for (const [id, c] of w.chans) want.set(id, c);
      w.port.close();
    }
    while (this.ws.length < n) this.ws.push(this.start());
    for (const c of [...want.values()].sort((a, b) => this.cost(b) - this.cost(a) || a.id - b.id)) {
      this.open(this.ws.reduce((a, b) => (this.load(b) < this.load(a) ? b : a)), c);
    }
  }

  private start(): W {
    const w: W = { chans: new Map(), port: null as never };
    w.port = this.make(
      (m) => this.heard(w, m),
      (why) => this.replace(w, why),
    );
    return w;
  }

  private open(w: W, c: PoolChan): void {
    w.chans.set(c.id, c);
    w.port.post({ type: 'open', ...c });
  }

  /** A worker that died, or whose decoder did (its memory can't be trusted after): a new one in its place. */
  private replace(w: W, why: string): void {
    const i = this.ws.indexOf(w);
    if (i < 0) return;
    w.port.close();
    const n = this.start();
    this.ws[i] = n;
    for (const c of w.chans.values()) this.open(n, c);
    this.onFail(why);
  }

  /** A frame off the wire, to its channel's worker. */
  frame(id: number, buf: ArrayBuffer, at: number): boolean {
    const w = this.ws.find((x) => x.chans.has(id));
    w?.port.post({ type: 'iq', buf, at }, [buf]);
    return !!w;
  }

  private heard(w: W, m: FromCore): void {
    // (said by one that has since been let go of, or moved away)
    if (!this.ws.includes(w) || !w.chans.has(m.id)) return;
    if (m.type === 'cycle') {
      const was = this.ms.get(m.id);
      this.ms.set(m.id, was === undefined ? m.ms : was + (m.ms - was) / 3);
    }
    this.on(m);
    if (m.type === 'failed') this.replace(w, m.message);
    else if (m.type === 'cycle') this.balance(w, m.id, m.periodMs);
  }

  /** A channel's decode is in, its next period not begun: on the least busy worker from now, if this is the busiest
   * and that's a good deal better. (A continuous mode's always has: it stays where it is, others go.) */
  private balance(w: W, id: number, periodMs: number): void {
    const c = w.chans.get(id)!;
    if (this.ws.length < 2 || this.now() >= periodMs + MODE[c.mode].periodMs - 50) return;
    const all = this.ws.map((x) => this.load(x));
    const top = Math.max(...all);
    const mine = this.load(w);
    if (mine < top) return;
    const least = this.ws[all.indexOf(Math.min(...all))]!;
    if (least === w || Math.max(mine - this.cost(c), this.load(least) + this.cost(c)) > mine * (1 - GAIN)) return;
    w.chans.delete(id);
    w.port.post({ type: 'close', id });
    this.open(least, c);
  }

  stop(): void {
    for (const w of this.ws) w.port.close();
    this.ws = [];
  }
}
