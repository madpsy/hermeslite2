// The skimmer's FT2 decoder on one band: Decodium's (web/ft2), a module of its own, as it looks again for what it heard
// two periods ago. Nothing here is answered, so a period's three windows (decoders/ft2.ts) are decoded together, when
// the last of them has come: a period of audio at a time, cut CUT_MS into each, and the end of the one before it.

import { Ft2Told, type Ft2Heard } from '../decoders/ft2told';
import { ENDS_MS, type Ft2Raw } from '../decoders/ft2ends';
import { PERIOD_MS } from '../decoders/spec';

export interface Ft2Module {
  decode(samples: Float32Array, options: object): Ft2Raw[];
}

const P = PERIOD_MS.ft2;
/** The windows, in the order they come. */
const ENDS = ENDS_MS.slice(0, 3);
const LAST = ENDS[2]!;
/** The period's audio ends this long after the period does. */
export const CUT_MS = LAST - P;
const N = P * 12;
const BEFORE = (LAST - ENDS[0]!) * 12;

export class Ft2Chan {
  private readonly buf = new Float32Array(BEFORE + N);
  private next = NaN;
  private readonly told = new Ft2Told();

  constructor(private readonly mod: Ft2Module) {}

  /** The next 3.75 s of audio, its first sample at `utcMs`: what's heard, each decode once. */
  decode(x: Float32Array, utcMs: number, opts: object): Ft2Heard[] {
    // (what's kept is the end of what came before: silence, if that isn't what this follows)
    if (Math.abs(utcMs - this.next) < 1) this.buf.copyWithin(0, N);
    else this.buf.fill(0, 0, BEFORE);
    this.next = utcMs + P;
    this.buf.set(x, BEFORE);
    return ENDS.flatMap((end) => {
      const back = LAST - end;
      const time = utcMs + P - back;
      const { hashed } = this.told;
      const raw = this.mod.decode(this.buf.slice(BEFORE - back * 12, BEFORE - back * 12 + N), { ...opts, time, ...(hashed.length ? { hashCalls: hashed } : {}) });
      return this.told.take(raw, time);
    });
  }
}
