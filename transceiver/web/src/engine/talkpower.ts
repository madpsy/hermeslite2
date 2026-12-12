// The talk power: how much the transmission averages against its peak power, while there's speech (the pauses left
// out): what compression, clipping and the post gain raise.

const TAU_MS = 2500;
/** Under this (dBFS) it's a pause. */
const PAUSE = -40;

export class TalkPower {
  private pow = 0;
  private ms = 0;
  private last: number | null = null;

  /** The server's average now (dBFS; 0 the peak power), or null while nothing's going through. */
  tick(avgDb: number | null, t: number): void {
    if (avgDb === null || !Number.isFinite(avgDb)) {
      this.last = null;
      return;
    }
    // (a new start: the old over's forgotten)
    if (this.last === null) this.pow = this.ms = 0;
    const dt = this.last === null ? 66 : Math.max(0, Math.min(500, t - this.last));
    this.last = t;
    if (avgDb < PAUSE) return;
    this.ms += dt;
    // (a plain mean until there's enough for a moving one)
    const a = Math.max(1 - Math.exp(-dt / TAU_MS), dt / Math.max(dt, this.ms, 1));
    this.pow += Math.min(1, a) * (10 ** (avgDb / 10) - this.pow);
  }

  /** dB against the peak power, or null before there's been any speech. */
  get db(): number | null {
    return this.ms > 300 ? 10 * Math.log10(Math.max(1e-9, this.pow)) : null;
  }
}

/** "18% (−7.5 dB)": of the peak power. */
export const talkText = (db: number): string => `${Math.round(10 ** (db / 10) * 100)}% (${db < -0.05 ? '−' : ''}${Math.abs(db).toFixed(1)} dB)`;
