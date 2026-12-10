// The decoder windows' small waterfall: the decoder's own 12 kHz audio, 0–3200 Hz for FT (a 2048-point spectrum
// every `hop` samples, 1024 by default: ~85 ms, half-overlapped) or a narrower range in finer bins for WSPR, the
// noise floor found as it goes, and where each period starts.

import { AudioSpectrum } from './fft';

export const TOP_HZ = 3200;
const FS = 12000;

/** The audio a waterfall shows: `n`-point spectra, `loHz` to `hiHz`. */
export interface Range {
  n: number;
  loHz: number;
  hiHz: number;
}
export const FT_RANGE: Range = { n: 2048, loHz: 0, hiHz: TOP_HZ };

export interface Line {
  /** dBFS by bin (FS/n Hz each), from the range's low edge (bin `first`) to its high one. */
  db: Float32Array;
  /** The bins across the range (`db` holds one more, the top edge's). */
  span: number;
  /** The fraction of a bin the range's low edge is past `db[0]`'s. */
  first: number;
  /** The noise floor, dB (a low percentile of the band, smoothed). */
  floor: number;
  /** The first line of a new period. */
  boundary: boolean;
}

export class FtWfLines {
  private spec: AudioSpectrum;
  private n: number;
  private lo: number;
  private bins: number;
  private span: number;
  private first: number;
  /** The bins the floor is found in (above 100 Hz). */
  private floorFrom: number;
  /** The bins the floor is found in, if not all above 100 Hz (setFloorBand: a narrow filter's passband). */
  private floorBand: [number, number] | null = null;
  /** Samples since the last line (the first waits for a whole FFT's worth). */
  private have = 0;
  private filled = false;
  private floor = NaN;
  private period = NaN;

  constructor(
    private periodMs: number,
    private hop = 1024,
    range: Range = FT_RANGE,
  ) {
    this.n = range.n;
    this.spec = new AudioSpectrum(range.n, FS);
    const bin = FS / range.n;
    this.lo = Math.floor(range.loHz / bin);
    this.first = range.loHz / bin - this.lo;
    this.span = (range.hiHz - range.loHz) / bin;
    this.bins = Math.ceil(this.first + this.span) + 1;
    this.floorFrom = Math.max(0, Math.round(100 / bin) - this.lo);
  }

  /** The noise floor from the audio between `loHz` and `hiHz` only (a narrow filter: the stopband's silence would
   * put the floor far under the passband's noise, and paint all of the passband bright); null: all of it again. */
  setFloorBand(band: [number, number] | null): void {
    if (!band) {
      this.floorBand = null;
      return;
    }
    const bin = FS / this.n;
    const a = Math.max(0, Math.round(band[0] / bin) - this.lo);
    const b = Math.min(this.bins, Math.round(band[1] / bin) - this.lo);
    this.floorBand = b - a >= 4 ? [a, b] : null;
    this.floor = NaN;
  }

  /** Audio in (with the UTC of its first sample, ms); each finished line to `out`. */
  push(x: Float32Array, utcMs: number, out: (l: Line) => void): void {
    let i = 0;
    while (i < x.length) {
      const need = this.filled ? this.hop : this.n;
      const take = Math.min(x.length - i, need - this.have);
      this.spec.push(x.subarray(i, i + take));
      this.have += take;
      i += take;
      if (this.have < need) break;
      this.have = 0;
      this.filled = true;
      const all = new Float32Array(this.lo + this.bins);
      this.spec.db(all);
      const db = all.slice(this.lo);
      const band = Array.from(this.floorBand ? db.subarray(this.floorBand[0], this.floorBand[1]) : db.subarray(this.floorFrom)).sort((a, b) => a - b);
      const f = band[Math.floor(band.length * 0.25)]!;
      this.floor = Number.isFinite(this.floor) ? this.floor + 0.15 * (f - this.floor) : f;
      const p = Math.floor((utcMs + (i * 1000) / FS) / this.periodMs);
      const boundary = Number.isFinite(this.period) && p !== this.period;
      this.period = p;
      out({ db, span: this.span, first: this.first, floor: this.floor, boundary });
    }
  }
}

/** A line as `width` RGBA pixels (its range's low edge at the left, the high one at the right), coloured by `lut` (256 RGBA) from 5 dB
 * under the floor to 35 dB over it; a period's first line as a grey rule. */
export function paint(l: Line, width: number, lut: Uint8Array): Uint8ClampedArray {
  const px = new Uint8ClampedArray(width * 4);
  const perPx = l.span / width;
  for (let x = 0; x < width; x++) {
    if (l.boundary) {
      px.set([110, 118, 130, 255], x * 4);
      continue;
    }
    // (the strongest bin under the pixel: a narrow signal isn't lost when there are more bins than pixels)
    const a = Math.floor(l.first + x * perPx);
    const b = Math.max(a + 1, Math.floor(l.first + (x + 1) * perPx));
    let v = -Infinity;
    for (let k = a; k < b && k < l.db.length; k++) v = Math.max(v, l.db[k]!);
    const t = Math.max(0, Math.min(1, (v - l.floor + 5) / 40));
    const c = Math.round(t * 255) * 4;
    px[x * 4] = lut[c]!;
    px[x * 4 + 1] = lut[c + 1]!;
    px[x * 4 + 2] = lut[c + 2]!;
    px[x * 4 + 3] = 255;
  }
  return px;
}
