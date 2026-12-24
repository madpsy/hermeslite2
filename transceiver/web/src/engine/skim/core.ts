// What a skimmer worker does (worker.ts is its shell, and loads the decoders): the channels it has, each one's I/Q cut
// into its periods (decoders/periods.ts), and their decodes, one at a time, the one due soonest first. A period still
// waiting when a newer one of its channel comes is dropped and said so: late work is never queued up. (A continuous
// mode's audio, modes.ts, is made without a seam between one period and the next.)
//
//   in:  {type: 'open', id, mode, dial, opts}  {type: 'opts', id, opts}  {type: 'close', id}
//        {type: 'iq', buf, at}     a frame off the wire, and when it came (the page's clock, ms)
//   out: {type: 'start', id, periodMs, at}     a decode begun; `at`: when its last sample came
//        {type: 'cycle', id, periodMs, at, done, ms, fill, found}
//        {type: 'skipped', id, periodMs, at}   a newer one overtook it
//        {type: 'short', id, periodMs, fill}   too much of it never came: not decoded
//        {type: 'failed', id, periodMs, message}

import { Cutter, MIN_FILL } from '../decoders/periods';
import type { FtRaw } from '../decoders/ftpool';
import type { WsprRaw } from '../decoders/wsprpool';
import type { News } from '../js8';
import { parse, Seamless, toAudio } from './iq';
import { MODE, type SkimMode } from './modes';

/** What a period gave. (`periodMs`: an FT2 decode's own period, the one it was in or one next to it.) */
export type Found = { ft: (FtRaw & { periodMs?: number })[] } | { wspr: WsprRaw[] } | { js8: News };
/** A channel's decoder: kept from period to period (it carries what it has heard). */
export interface ChanDecoder {
  /** `utcMs`: the audio's first sample's time (the period's start, but for a continuous mode's). */
  decode(audio: Float32Array, periodMs: number, opts: object, utcMs: number): Found;
  close(): void;
}
export type Opener = (mode: SkimMode, dial: number) => Promise<ChanDecoder>;

export type ToCore =
  | { type: 'open'; id: number; mode: SkimMode; dial: number; opts: object }
  | { type: 'opts'; id: number; opts: object }
  | { type: 'close'; id: number }
  | { type: 'iq'; buf: ArrayBuffer; at: number };
export type FromCore =
  | { type: 'start'; id: number; periodMs: number; at: number }
  | { type: 'cycle'; id: number; periodMs: number; at: number; done: number; ms: number; fill: number; found: Found }
  | { type: 'skipped'; id: number; periodMs: number; at: number }
  | { type: 'short'; id: number; periodMs: number; fill: number }
  | { type: 'failed'; id: number; periodMs: number; message: string };

interface Chan {
  id: number;
  mode: SkimMode;
  dial: number;
  opts: object;
  cutter: Cutter;
  seamless: Seamless | null;
  dec: ChanDecoder | null;
  /** When the frame being cut came. */
  at: number;
}
interface Job {
  c: Chan;
  periodMs: number;
  iq: Float32Array;
  fill: number;
  at: number;
}

export class Core {
  private chans = new Map<number, Chan>();
  private queue: Job[] = [];
  private running = false;

  constructor(
    private readonly open: Opener,
    private readonly post: (m: FromCore) => void,
    private readonly now: () => number = () => Date.now(),
    /** Lets what has come meanwhile in. */
    private readonly breathe: () => Promise<void> = () => new Promise((r) => setTimeout(r, 0)),
  ) {}

  message(m: ToCore): void {
    if (m.type === 'open') {
      this.close(m.id);
      const i = MODE[m.mode];
      const c: Chan = { id: m.id, mode: m.mode, dial: m.dial, opts: m.opts, dec: null, at: 0, cutter: null as never, seamless: i.continuous && new Seamless(i.rate, i.offset, i.half) };
      const use = (i.decodeAt * i.rate) / 12000;
      c.cutter = new Cutter(i.periodMs, i.rate, (p) => this.cut(c, p.startMs, p.samples, p.fill), use, 2, 0);
      this.chans.set(m.id, c);
    } else if (m.type === 'opts') {
      const c = this.chans.get(m.id);
      if (c) c.opts = m.opts;
    } else if (m.type === 'close') this.close(m.id);
    else {
      const f = parse(m.buf);
      const c = f && this.chans.get(f.id);
      if (!c || f.rate !== MODE[c.mode].rate) return;
      c.at = m.at;
      // (a cutter's periods start on UTC: given the time earlier by how late a mode's are cut, they're cut then)
      const late = MODE[c.mode].continuous?.late ?? 0;
      c.cutter.push(f.iq, f.utcMs - late, f.gap, m.at - late);
    }
  }

  private close(id: number): void {
    const c = this.chans.get(id);
    if (!c) return;
    this.chans.delete(id);
    this.queue = this.queue.filter((j) => j.c !== c);
    c.dec?.close();
    c.dec = null;
  }

  private cut(c: Chan, periodMs: number, iq: Float32Array, fill: number): void {
    // (a continuous mode's: whatever came is worth having, as what comes next goes on from it)
    if (fill < MIN_FILL && !MODE[c.mode].continuous) {
      this.post({ type: 'short', id: c.id, periodMs, fill });
      return;
    }
    const i = this.queue.findIndex((j) => j.c === c);
    if (i >= 0) {
      const old = this.queue[i]!;
      this.queue.splice(i, 1);
      this.post({ type: 'skipped', id: c.id, periodMs: old.periodMs, at: old.at });
    }
    this.queue.push({ c, periodMs, iq, fill, at: c.at });
    void this.run();
  }

  /** The waiting one whose next period begins soonest (a continuous mode's has begun already: is cut soonest). */
  private next(): Job | undefined {
    let best = -1;
    let due = Infinity;
    this.queue.forEach((j, at) => {
      const i = MODE[j.c.mode];
      const d = j.periodMs + i.periodMs * (i.continuous ? 2 : 1) + (i.continuous?.late ?? 0);
      if (d < due) [best, due] = [at, d];
    });
    return best < 0 ? undefined : this.queue.splice(best, 1)[0];
  }

  private async run(): Promise<void> {
    if (this.running) return;
    this.running = true;
    try {
      // (every band's period ends in the same moment: the rest of them in first, so the soonest is chosen from all)
      await this.breathe();
      for (let j = this.next(); j; j = this.next()) {
        await this.decode(j);
        await this.breathe();
      }
    } finally {
      this.running = false;
    }
  }

  private async decode(j: Job): Promise<void> {
    const { c } = j;
    const i = MODE[c.mode];
    this.post({ type: 'start', id: c.id, periodMs: j.periodMs, at: j.at });
    try {
      if (!c.dec) {
        const d = await this.open(c.mode, c.dial);
        // (closed while it loaded)
        if (this.chans.get(c.id) !== c) return d.close();
        c.dec = d;
      }
      const t = this.now();
      const a = c.seamless ? c.seamless.push(j.iq, j.periodMs + (i.continuous?.late ?? 0)) : { x: toAudio(j.iq, i.rate, i.offset, i.half), utcMs: j.periodMs };
      const found = c.dec.decode(a.x, j.periodMs, c.opts, a.utcMs);
      const done = this.now();
      this.post({ type: 'cycle', id: c.id, periodMs: j.periodMs, at: j.at, done, ms: done - t, fill: j.fill, found });
    } catch (e) {
      this.post({ type: 'failed', id: c.id, periodMs: j.periodMs, message: String((e as Error)?.message ?? e) });
    }
  }
}
