// The time a message takes between this page and the server: half of a ping's round trip on the connection the
// spectrum and the audio come by, so what waits there ahead of it counts too, as it does for them. (Each way can't
// be timed apart: the two clocks aren't the same to a millisecond.)

/** How often a ping goes. */
export const PING_MS = 500;
/** Round trips kept: the middle one of the last 3 s is shown, so a moment's hold-up doesn't make it jump. */
const KEEP = 6;
/** A ping unanswered this long: there's no telling. */
export const LOST_MS = 2500;

export interface LatencyNow {
  /** One way, ms; null while the server isn't answering. */
  ms: number | null;
  /** The shortest and the longest of those kept, one way, ms. */
  lo: number;
  hi: number;
}

export class Latency {
  private trips: number[] = [];
  /** The pings not answered yet, when each went. */
  private waiting: number[] = [];

  /** A ping goes at `now` (it carries that, and the answer brings it back). */
  sent(now: number): void {
    this.waiting.push(now);
    // (none answered for long: the oldest is what matters)
    if (this.waiting.length > 100) this.waiting.splice(1, 1);
  }

  /** The answer to the one sent at `sentAt`. */
  pong(sentAt: number, now: number): void {
    if (!(now >= sentAt)) return;
    this.waiting = this.waiting.filter((t) => t > sentAt); // (they're answered in order)
    this.trips.push(now - sentAt);
    if (this.trips.length > KEEP) this.trips.shift();
  }

  /** The connection went: its times with it. */
  reset(): void {
    this.trips = [];
    this.waiting = [];
  }

  /** As things stand; null before the first answer. */
  read(now: number): LatencyNow | null {
    const lost = this.waiting.length > 0 && now - this.waiting[0]! > LOST_MS;
    if (!this.trips.length) return lost ? { ms: null, lo: NaN, hi: NaN } : null;
    const s = [...this.trips].sort((a, b) => a - b);
    const mid = s.length >> 1;
    const median = s.length % 2 ? s[mid]! : (s[mid - 1]! + s[mid]!) / 2;
    return { ms: lost ? null : median / 2, lo: s[0]! / 2, hi: s.at(-1)! / 2 };
  }
}

/** Milliseconds as shown: tenths under 10. */
export const fmtMs = (ms: number): string => (ms < 9.95 ? ms.toFixed(1) : ms.toFixed(0));
