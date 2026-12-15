// A decoder's audio cut into its periods on UTC (FT8 15 s, FT4 7.5 s): each sample placed by its time, so a period
// starts exactly on its boundary. Times come from the audio's stamps (the server's clock: when the sample was at
// the antenna); between stamps the samples are counted, so none is dropped or repeated within a period. The count
// runs at the radio's clock and the stamps at the server's, which drift apart by their ppm: at each period boundary
// the stamps are taken again if the count is more than ANCHOR_MS from them (what moves there is past the decode
// point, never decoded). A stamp more than 50 ms from the count is a jump, taken at once. With no stamps, the
// browser's clock at arrival.
//
// A period goes to the decoder when its decode point's sample is in, not at its end: WSJT-X decodes FT8 at half-symbol
// step 50 (50 × 3456 samples, 14.4 s) and FT4 at 21 (6.05 s), so a reply is ready before the next period starts.
// What comes after that point is left out (zeros), as WSJT-X's decoder never sees it.

export interface Period {
  /** Its start, ms since the epoch (a multiple of the period). */
  startMs: number;
  /** The whole period, zero where nothing came. */
  samples: Float32Array;
  /** How much of it came, to the decode point (0–1). */
  fill: number;
}

/** How far the count may be from the stamps at a period boundary before they're taken again (3 samples at 12 kHz). */
export const ANCHOR_MS = 0.25;

/** What a period needs to be worth decoding. */
export const MIN_FILL = 0.5;

export class Cutter {
  private readonly n: number;
  /** The samples decoded (the decode point), from the period's start. */
  private readonly use: number;
  /** This period's gone to the decoder (the rest of it is dropped). */
  private sent = false;
  /** When the next sample is due (ms since the epoch); NaN: not known. */
  private next = NaN;
  private start = NaN;
  private buf: Float32Array | null = null;
  private filled = 0;
  /** Whether the times are the server's (stamps), not the browser's. */
  stamped = false;

  constructor(
    readonly periodMs: number,
    readonly rate: number,
    private readonly emit: (p: Period) => void,
    use?: number,
    /** Values a sample (2: I and Q, interleaved). */
    private readonly width = 1,
    /** A period with less of it than this isn't emitted. */
    private readonly minFill = MIN_FILL,
  ) {
    // (a whole number of samples a period: FT8 180,000 and FT4 90,000 at 12 kHz)
    this.n = Math.round((periodMs / 1000) * rate);
    this.use = Math.min(this.n, use ?? this.n);
  }

  /** A block: `utcMs` its first sample's stamp (NaN: none), `nowMs` the browser's clock now. */
  push(x: Float32Array, utcMs: number, discontinuity: boolean, nowMs: number): void {
    if (!x.length) return;
    const len = x.length / this.width;
    const dur = (len * 1000) / this.rate;
    let t0: number;
    if (Number.isFinite(utcMs)) {
      this.stamped = true;
      const apart = Math.abs(utcMs - this.next);
      const jump = !Number.isFinite(this.next) || discontinuity || apart > 50;
      // (a boundary in this block: the stamps again, if the count has drifted from them)
      const boundary = Math.floor(this.next / this.periodMs) !== Math.floor((this.next + dur) / this.periodMs);
      t0 = jump || (boundary && apart > ANCHOR_MS) ? utcMs : this.next;
    } else {
      this.stamped = false;
      const arrived = nowMs - dur;
      t0 = !Number.isFinite(this.next) || discontinuity || Math.abs(arrived - this.next) > 1000 ? arrived : this.next;
    }
    this.next = t0 + dur;
    // By whole sample numbers since the epoch (exact in a double), so a sample is in one period or the next, never
    // both: the first one's number, then one more each.
    let idx = Math.round((t0 * this.rate) / 1000);
    let i = 0;
    while (i < len) {
      const pi = Math.floor(idx / this.n);
      const ps = pi * this.periodMs;
      if (ps !== this.start) {
        this.flush();
        this.start = ps;
        this.buf = new Float32Array(this.n * this.width);
        this.filled = 0;
        this.sent = false;
      }
      const off = idx - pi * this.n;
      const k = Math.min(len - i, this.n - off);
      if (!this.sent && off < this.use) {
        const kk = Math.min(k, this.use - off);
        this.buf!.set(x.subarray(i * this.width, (i + kk) * this.width), off * this.width);
        this.filled += kk;
        if (off + kk >= this.use) this.flush();
      }
      i += k;
      idx += k;
    }
  }

  /** Drop what's been gathered (a retune: the period is no longer one signal). */
  reset(): void {
    this.buf = null;
    this.start = NaN;
    this.filled = 0;
    this.next = NaN;
    this.sent = false;
  }

  /** How far into its period the audio has got (0–1), or NaN. */
  progress(): number {
    return Number.isFinite(this.next) ? ((this.next % this.periodMs) + this.periodMs) % this.periodMs / this.periodMs : NaN;
  }

  /** The period to the decoder (once), if enough of it came. The cutter stays on the period (its later samples
   * dropped) until the next one starts. */
  private flush(): void {
    const b = this.buf;
    if (!b || this.sent) return;
    this.sent = true;
    const fill = Math.min(1, this.filled / this.use);
    if (fill >= this.minFill) this.emit({ startMs: this.start, samples: b, fill });
  }
}

/** A period's start as WSJT-X writes it: HHMMSS (UTC). */
export function hhmmss(ms: number): number {
  const d = new Date(ms);
  return d.getUTCHours() * 10000 + d.getUTCMinutes() * 100 + d.getUTCSeconds();
}
