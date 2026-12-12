// What a stage that turns the audio down or up (the gate, the compressor, the leveller…) has been doing: its gain now,
// the furthest it went, held, and the last seconds of it, for the meter in its card. The figures come from the server
// about 15 times a second, each the furthest from 0 since the one before.

/** One step of the history, and how many are kept (8 s). */
export const STEP_MS = 50;
export const STEPS = 160;
/** The peak's mark: held, then falling. */
const HOLD_MS = 1500;
const FALL_DB_S = 12;
/** The bar's own fall, so a short dip can be seen. */
const BAR_FALL_DB_S = 40;
/** Nothing drawn for longer than this (the window hidden): the time between isn't known. */
const GAP_MS = 500;

/** The one further from 0. */
const further = (a: number, b: number) => (Math.abs(b) > Math.abs(a) ? b : a);
/** `was` fallen towards `to` by `by` dB, never past it; at `to` at once if that's further, or the other way. */
function fallen(was: number, to: number, by: number): number {
  if (was * to < 0 || Math.abs(to) >= Math.abs(was)) return to;
  return Math.sign(was) * Math.max(Math.abs(to), Math.abs(was) - by);
}

export class GainHistory {
  /** Gains in dB (under 0 a cut, over it a lift), the oldest first; NaN where nothing was running. */
  readonly past = new Float32Array(STEPS).fill(NaN);
  /** The bar and the peak's mark, dB. */
  now = 0;
  peak = 0;
  private peakAt = 0;
  private last: number | null = null;
  private into = 0;

  /** The gain at time `t` (ms): dB, or null while the stage isn't running (the history stands still). */
  tick(db: number | null, t: number): void {
    if (db === null || !Number.isFinite(db)) {
      this.last = null;
      this.now = 0;
      this.peak = 0;
      return;
    }
    const dt = this.last === null ? 0 : Math.max(0, t - this.last);
    const fresh = this.last === null;
    this.last = t;
    this.now = fallen(this.now, db, (BAR_FALL_DB_S * dt) / 1000);
    if (Math.abs(db) >= Math.abs(this.peak)) {
      this.peak = db;
      this.peakAt = t;
    } else if (t - this.peakAt > HOLD_MS) this.peak = fallen(this.peak, db, (FALL_DB_S * dt) / 1000);

    // (a new run starts a step of its own, after a break in the line)
    if (fresh && !Number.isNaN(this.past[STEPS - 1]!)) {
      this.shift(2);
      this.into = 0;
    }
    this.into += dt;
    const n = Math.floor(this.into / STEP_MS);
    if (n > 0) {
      this.into -= n * STEP_MS;
      this.shift(n);
      // (steps between two frames: the same gain, unless it was too long to say)
      if (dt <= GAP_MS) for (let i = Math.max(0, STEPS - n); i < STEPS; i++) this.past[i] = db;
    }
    const was = this.past[STEPS - 1]!;
    this.past[STEPS - 1] = Number.isNaN(was) ? db : further(was, db);
  }

  private shift(n: number): void {
    const k = Math.min(n, STEPS);
    this.past.copyWithin(0, k);
    this.past.fill(NaN, STEPS - k);
  }
}
