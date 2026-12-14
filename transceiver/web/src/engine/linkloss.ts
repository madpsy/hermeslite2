// The radio link's losses over a sliding second, from the server's running totals (datagrams and lost, pushed about
// once a second), and whether they're worth a warning: some loss is normal, so only more than WARN_FRACTION of the
// last second's datagrams, held a few seconds.

export const WINDOW_MS = 1000;
export const WARN_FRACTION = 0.01;
export const HOLD_MS = 3000;

interface Sample {
  at: number;
  lost: number;
  datagrams: number;
}

export class LinkLoss {
  private samples: Sample[] = [];
  private warnAt = -Infinity;
  /** Lost in the last second. */
  lost = 0;
  /** Datagrams in the last second. */
  datagrams = 0;

  /** The server's totals, as of `at` (ms). */
  push(lost: number, datagrams: number, at: number): void {
    const last = this.samples[this.samples.length - 1];
    if (last && (lost < last.lost || datagrams < last.datagrams)) this.samples = []; // (restarted: counts from 0)
    if (last && last.lost === lost && last.datagrams === datagrams && at - last.at < WINDOW_MS) return;
    this.samples.push({ at, lost, datagrams });
    // (the newest sample at least a second old, and everything after it)
    let i = this.samples.length - 1;
    while (i > 0 && at - this.samples[i]!.at < WINDOW_MS) i--;
    this.samples = this.samples.slice(i);
    const base = this.samples[0]!;
    this.lost = lost - base.lost;
    this.datagrams = datagrams - base.datagrams;
    if (this.datagrams + this.lost > 0 && this.lost / (this.datagrams + this.lost) > WARN_FRACTION) this.warnAt = at;
  }

  /** Whether to show the link as losing (at `now`). */
  warn(now: number): boolean {
    return now - this.warnAt < HOLD_MS;
  }
}
