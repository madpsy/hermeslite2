// CW speed from the keying itself: the note's level at the pitch (mixed to zero and smoothed, a millisecond a step),
// keyed when it is well above the noise, each key-down timed. The key-downs fall in two groups, dits and dahs (a dah
// three dits); the dit's length is the speed (PARIS: a dit is 1.2 / WPM s). Each key-down measures short or long by
// the same few ms (the edges, the threshold; a keyer's weighting), so the dit is taken from the difference, a dah
// less a dit being two dits, which that leaves out. The reader's own figure isn't used: on
// clean CW it is mostly 0, and wrong at lower speeds.

/** Key-downs kept for the estimate, and how many it needs (with dits and dahs both among them). */
const KEEP = 40;
const NEED = 8;
/** Key-downs outside this are not elements (clicks; a tune-up), ms. */
const SHORTEST_MS = 12;
const LONGEST_MS = 800;

export class CwSpeed {
  private ph = 0;
  private i1 = 0;
  private q1 = 0;
  private i2 = 0;
  private q2 = 0;
  private acc = 0;
  private n = 0;
  private floor = 0;
  private peak = 0;
  private down = false;
  private ms = 0;
  /** The key-down's highest level: one that only just crossed the threshold is noise, not an element. */
  private top = 0;
  private marks: number[] = [];
  /** Audio taken (ms), and where in it the last dit or dah ended; NaN: none yet. */
  private t = 0;
  private lastAt = NaN;
  private maybeAt = -Infinity;
  /** The dit, ms (0: not known), as the speed was last worked out. */
  private dit = 0;
  private readonly per: number;
  private readonly a: number;

  constructor(private readonly rate: number) {
    // (a level each millisecond; smoothed by two one-pole stages, ~80 Hz: a 40 WPM dit, 30 ms, is still whole)
    this.per = Math.max(1, Math.round(rate / 1000));
    this.a = 1 - Math.exp((-2 * Math.PI * 80) / rate);
  }

  reset(): void {
    this.floor = this.peak = 0;
    this.down = false;
    this.ms = 0;
    this.marks = [];
    this.lastAt = NaN;
    this.dit = 0;
  }

  /** Audio at the rate, the note heard at `pitch` Hz. */
  push(x: Float32Array, pitch: number): void {
    if (!(pitch > 0)) {
      this.t += (x.length * 1000) / this.rate;
      return;
    }
    const w = (2 * Math.PI * pitch) / this.rate;
    const a = this.a;
    for (let k = 0; k < x.length; k++) {
      const v = x[k]!;
      this.i1 += a * (v * Math.cos(this.ph) - this.i1);
      this.q1 += a * (v * Math.sin(this.ph) - this.q1);
      this.i2 += a * (this.i1 - this.i2);
      this.q2 += a * (this.q1 - this.q2);
      this.ph += w;
      if (this.ph > 2 * Math.PI) this.ph -= 2 * Math.PI;
      this.acc += this.i2 * this.i2 + this.q2 * this.q2;
      if (++this.n === this.per) {
        this.level(Math.sqrt(this.acc / this.n));
        this.acc = 0;
        this.n = 0;
      }
    }
  }

  /** One millisecond's level: the floor follows the quiet slowly up and quickly down, the peak the reverse; keyed
   * (with hysteresis) above the middle, when the note stands well clear of the floor. */
  private level(m: number): void {
    this.t++;
    this.floor = this.floor === 0 ? m : m < this.floor ? this.floor + (m - this.floor) * 0.05 : this.floor + (m - this.floor) * 0.0005;
    this.peak = m > this.peak ? this.peak + (m - this.peak) * 0.3 : this.peak + (m - this.peak) * 0.0005;
    const clear = this.peak > this.floor * 3;
    const mid = this.floor + (this.peak - this.floor) * (this.down ? 0.4 : 0.6);
    const down = clear && m > mid;
    if (down) {
      this.ms++;
      this.top = Math.max(this.top, m);
    }
    if (this.down && !down) {
      const strong = this.top >= this.floor + (this.peak - this.floor) * 0.8;
      if (strong && this.ms >= SHORTEST_MS && this.ms <= LONGEST_MS) {
        this.marks = [...this.marks.slice(-(KEEP - 1)), this.ms];
        // (at the speed known, shorter than half a dit is static)
        if (this.dit > 0 && this.ms >= this.dit * 0.6 && this.ms <= this.dit * 4.5) {
          // (and a lone one after a silence: keying comes in runs)
          if (this.t - this.maybeAt < this.dit * 15) this.lastAt = this.t;
          this.maybeAt = this.t;
        }
      }
      this.ms = 0;
      this.top = 0;
    }
    this.down = down;
  }

  /** The speed, WPM: 0 until there are enough key-downs, dits and dahs both. */
  wpm(): number {
    const w = speedOf(this.marks);
    const known = this.dit > 0;
    if (w > 0) this.dit = 1200 / w;
    if (!known && w > 0) this.lastAt = this.t;
    return w;
  }

  /** The dit, ms (0: not known). */
  ditMs(): number {
    return this.dit;
  }

  /** How long since the last dit or dah, ms; NaN: not told (no speed yet, so static can't be told from keying). */
  quietMs(): number {
    if (!(this.dit > 0)) return NaN;
    return this.t - this.lastAt;
  }
}

/** The speed from key-down lengths (ms): the dit length that explains the most keyed time, as dits (about it) and
 * dahs (about three of it), both there; what fits neither (noise: short blips) is left out. The dit is then half a dah less a dit. 0:
 * not enough, or not dits and dahs. */
export function speedOf(marks: number[]): number {
  if (marks.length < NEED) return 0;
  const s = [...marks].sort((a, b) => a - b);
  const med = (v: number[]) => v[v.length >> 1]!;
  let best: { dits: number[]; dahs: number[] } | null = null;
  let score = 0;
  let count = 0;
  for (const d of new Set(s)) {
    const dits = s.filter((m) => m >= d * 0.75 && m <= d * 1.3);
    const dahs = s.filter((m) => m >= d * 2.2 && m <= d * 4);
    if (dits.length < 2 || dahs.length < 2) continue;
    const t = dits.reduce((a, m) => a + m, 0) + dahs.reduce((a, m) => a + m, 0);
    if (t > score) {
      score = t;
      count = dits.length + dahs.length;
      best = { dits, dahs };
    }
  }
  if (!best || count < NEED * 0.75) return 0;
  const { dits, dahs } = best;
  const dit = (med(dahs) - med(dits)) / 2;
  if (!(dit > 0)) return 0;
  return Math.round((1200 / dit) * 10) / 10;
}
