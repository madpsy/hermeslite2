// The spectrum's peak-hold trace, and the waterfall's time marks: what the panadapter keeps beside its lines.

export type PeakMode = 'off' | 'hold' | 'decay';

/** How fast a decaying peak falls (dB/s): a burst stays visible a few seconds, then gives way. */
export const DECAY_DB_S = 6;

/** The highest level each line pixel has reached: held, or falling DECAY_DB_S. A different view (another start, scale
 * or width) starts it again, since its pixels are other frequencies. */
export class PeakHold {
  mode: PeakMode = 'off';
  values: Float32Array | null = null;
  f0 = 0;
  hzpp = 0;
  private at = 0;

  push(db: Float32Array, f0: number, hzpp: number, nowMs: number): void {
    if (this.mode === 'off') {
      this.values = null;
      return;
    }
    const v = this.values;
    if (!v || v.length !== db.length || f0 !== this.f0 || hzpp !== this.hzpp) {
      this.values = Float32Array.from(db);
      this.f0 = f0;
      this.hzpp = hzpp;
      this.at = nowMs;
      return;
    }
    const fall = this.mode === 'decay' ? (DECAY_DB_S * Math.max(0, Math.min(nowMs - this.at, 1000))) / 1000 : 0;
    this.at = nowMs;
    for (let i = 0; i < v.length; i++) v[i] = Math.max(db[i]!, v[i]! - fall);
  }

  clear(): void {
    this.values = null;
  }
}

/** Seconds between the waterfall's time marks: the shortest of the usual steps that keeps them `minPx` apart at
 * `rowsPerS` rows a second (a row a pixel). */
export function markEvery(rowsPerS: number, minPx = 60): number {
  const steps = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
  if (!(rowsPerS > 0)) return 60;
  return steps.find((s) => s * rowsPerS >= minPx) ?? 3600;
}

/** The marks' spacing with hysteresis: `cur` (the one in use) is kept while marks stay at least 45 px apart and a
 * denser step wouldn't still leave 75 px, so a line rate near a boundary doesn't flip it frame to frame. */
export function markStep(rowsPerS: number, cur: number): number {
  if (!(rowsPerS > 0)) return cur > 0 ? cur : 60;
  if (cur > 0 && cur * rowsPerS >= 45 && markEvery(rowsPerS, 75) >= cur) return cur;
  return markEvery(rowsPerS);
}

/** A mark's label: local time, to the second when they come closer than a minute. */
export function markLabel(ms: number, every: number): string {
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, '0');
  return every < 60 ? `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}` : `${p(d.getHours())}:${p(d.getMinutes())}`;
}
