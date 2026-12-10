// Zero-beat: where a CW signal is against the receiver (its offset from where the receiver listens; 0 is on
// frequency, heard at the pitch). The server reports a steady carrier only while it's keyed long enough (100 ms),
// so a reading is held through the gaps between elements.

/** How long a reading stands after the carrier is last seen, ms. */
export const HOLD_MS = 2000;
/** Within this, on frequency (Hz). */
export const ON_HZ = 10;

export class Hold {
  private v: { off: number; db: number; at: number } | null = null;

  /** A meter reading: the carrier's offset (Hz) and level, or none. */
  update(off: number | null, db: number, now: number): void {
    if (off !== null && Number.isFinite(off)) this.v = { off, db, at: now };
  }

  /** The reading, its age (0..1 of the hold), or null once it's gone. */
  get(now: number): { off: number; db: number; age: number } | null {
    if (!this.v) return null;
    const age = (now - this.v.at) / HOLD_MS;
    if (age > 1) {
      this.v = null;
      return null;
    }
    return { off: this.v.off, db: this.v.db, age: Math.max(0, age) };
  }

  clear(): void {
    this.v = null;
  }
}

/** The dial that puts the carrier on frequency: moved by its offset, to the hertz. */
export function zeroDial(dial: number, off: number): number {
  return Math.round(dial + off);
}

/** The needle's place on a scale of ±`span` Hz: −1..1, held at the ends. */
export function needle(off: number, span: number): number {
  return Math.max(-1, Math.min(1, off / span));
}
