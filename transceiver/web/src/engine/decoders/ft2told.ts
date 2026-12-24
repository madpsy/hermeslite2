// What an FT2 decoder's windows hear, told once (ft2.ts, and the skimmer's skim/ft2chan.ts): a transmission whole in two
// windows is decoded in both. And the period it belongs to: FT2's stations keep to their 3.75 s slots only roughly.

import { senderOf, stdCall } from '../ftseq';
import type { Ft2Raw } from './ft2ends';
import { FT2_START_MS, PERIOD_MS } from './spec';

const P = PERIOD_MS.ft2;
/** The signal, ms. */
const LENGTH_MS = 2520;
/** The same message this near in frequency and time is the same transmission. */
const SAME_HZ = 10;
const SAME_MS = 600;
/** The compound and special calls heard that are kept, the newest first. */
const HASHED = 20;

/** A decode, the period its middle is in, and its dt from where a signal starts in one by the clock (as FT8's and FT4's). */
export type Ft2Heard = Ft2Raw & { periodMs: number };

export class Ft2Told {
  private recent: { message: string; freq: number; startMs: number }[] = [];
  /** Compound and special calls (PJ4/K1ABC) heard: most messages have only their hash, and the decoder has to know
   *  whose it is. */
  hashed: string[] = [];

  /** The decodes of a window that ended at `endMs`, those of an earlier window's left out. */
  take(raw: readonly Ft2Raw[], endMs: number): Ft2Heard[] {
    const windowMs = endMs - P;
    this.recent = this.recent.filter((r) => r.startMs > windowMs - 2 * P);
    const out: Ft2Heard[] = [];
    for (const r of raw) {
      const startMs = windowMs + (r.dt + 0.5) * 1000;
      if (this.recent.some((x) => x.message === r.message && Math.abs(x.freq - r.freq) <= SAME_HZ && Math.abs(x.startMs - startMs) <= SAME_MS)) continue;
      this.recent.push({ message: r.message, freq: r.freq, startMs });
      const periodMs = Math.floor((startMs + LENGTH_MS / 2) / P) * P;
      out.push({ ...r, periodMs, dt: Math.round((startMs - periodMs - FT2_START_MS) / 10) / 100 });
      const { call } = senderOf(r.message);
      if (call.length > 2 && call !== '...' && !r.lowConfidence && !stdCall(call)) this.hashed = [call, ...this.hashed.filter((c) => c !== call)].slice(0, HASHED);
    }
    return out;
  }

  /** Another dial: nothing heard is on it. */
  retuned(): void {
    this.recent = [];
  }
}
