// Scales and peak hold for the transmit meters.

/** A step of 1, 2 or 5 × 10^n near `x`. */
export function niceStep(x: number): number {
  const e = 10 ** Math.floor(Math.log10(Math.max(x, 1e-9)));
  const m = x / e;
  return (m <= 1 ? 1 : m <= 2 ? 2 : m <= 5 ? 5 : 10) * e;
}

/** The power meter's full scale and ticks for a radio whose ceiling is `maxW`: a fifth above it, ticks at a
 * round step (a 5 W HL2: 0–6 W, every 1 W). */
export function powerScale(maxW: number): { full: number; ticks: number[] } {
  const ceiling = maxW > 0 ? maxW : 5;
  const step = niceStep((ceiling * 1.2) / 6);
  const full = Math.ceil((ceiling * 1.2) / step - 1e-9) * step;
  const ticks: number[] = [];
  for (let t = 0; t <= full + 1e-9; t += step) ticks.push(+t.toFixed(6));
  return { full, ticks };
}

/** A linear amplifier's output from the radio's power and its gain (dB): an estimate, as if it never ran out of
 * headroom. */
export function ampOut(radioW: number, gainDb: number): number {
  return radioW > 0 && Number.isFinite(gainDb) ? radioW * 10 ** (gainDb / 10) : 0;
}

export const SWR_FULL = 5;
/** Where an SWR sits on the meter: 1:1 at the left, 5:1 at the right, logarithmic (2:1 is 43 %). */
export function swrPos(swr: number): number {
  if (!(swr > 1)) return 0;
  return Math.min(1, Math.log(swr) / Math.log(SWR_FULL));
}

/** A peak marker: rises at once, holds, then falls (in scale fractions per second). */
export class PeakHold {
  private v = 0;
  private at = 0;
  constructor(
    private holdMs = 1500,
    private fallPerS = 0.6,
  ) {}
  update(pos: number, now: number): number {
    if (pos >= this.v) {
      this.v = pos;
      this.at = now;
    } else if (now - this.at > this.holdMs) {
      const fell = (this.fallPerS * (now - this.at - this.holdMs)) / 1000;
      this.v = Math.max(pos, this.v - fell);
      this.at = now - this.holdMs;
    }
    return this.v;
  }
  reset(): void {
    this.v = 0;
  }
}
