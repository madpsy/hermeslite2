// Saving a moment after a change, whatever else is going on. The server repeats its reports many times a second
// (a transmitter's meters, the RF gain), each a new copy of the same settings: a debounce would be put off for as
// long as they keep coming, and never save. This saves within `ms` of a change, at most once per `ms`, and an offer
// of what was offered last (by its key) costs nothing.

export class Settle {
  private last: string | null = null;
  private pending: (() => void) | null = null;
  private t: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly ms = 400) {}

  /** `key`: what would be saved (its content, not the object); `save`: saves it (the latest offered is the one run). */
  offer(key: string, save: () => void): void {
    if (key === this.last) return;
    this.last = key;
    this.pending = save;
    if (this.t !== null) return;
    this.t = setTimeout(() => {
      this.t = null;
      const f = this.pending;
      this.pending = null;
      f?.();
    }, this.ms);
  }

  /** Nothing to save (what's pending is dropped); the next offer counts as a change. */
  cancel(): void {
    if (this.t !== null) clearTimeout(this.t);
    this.t = null;
    this.pending = null;
    this.last = null;
  }
}
