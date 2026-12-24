// The decoder windows' small waterfall: the decoder's own 12 kHz audio, 0–3200 Hz for FT or a narrower range in
// finer bins for WSPR and CW, the noise floor found as it goes, and where each period starts. Drawn for contrast:
// a Hann window (FT8's tones, 6.25 Hz apart, stay apart), a few spectra averaged (the noise's speckle calmed), and
// the colours from just over the floor (the noise near black, a signal bright).

import { AudioSpectrum } from './fft';

export const TOP_HZ = 3200;
/** The colours: black up to this far over the noise floor (dB)… */
export const FLOOR_DB = 2;
/** …and the brightest this far over that, at least (a quiet band's weak signals bright)… */
export const RANGE_DB = 18;
/** …or as far as the band's strongest signals reach, up to this (a busy band's loud ones keep their tone steps
 * rather than saturating). */
export const RANGE_MAX_DB = 40;
/** A spectrum's quartile under this (dB) is silence (a muted receiver's, through its codec), not a band's noise. */
export const SILENCE_DB = -130;

/** How lines are made: `avg` spectra averaged (power) in each, and every `every`th spectrum a line. */
export interface Look {
  avg: number;
  every: number;
}
/** FT: a spectrum every 512 samples (43 ms), three averaged, a line every other one (85 ms: the history as long as
 * before, the tone steps sharp). */
export const FT_LOOK: Look = { avg: 3, every: 2 };
/** One spectrum a line (CW's: its long window already smooth). */
export const PLAIN: Look = { avg: 1, every: 1 };
/** WSPR: a line every 0.5 s, the last three averaged (1.5 s: its tones last 0.68 s, its weak traces show). */
export const WSPR_LOOK: Look = { avg: 3, every: 1 };
const FS = 12000;

/** The audio a waterfall shows: `n`-point spectra, `loHz` to `hiHz`. */
export interface Range {
  n: number;
  loHz: number;
  hiHz: number;
}

/** The band a waterfall's noise floor is found in: the receiver's passband (audio Hz) while it's narrower than the
 * view (`loHz`–`hiHz`; its stopband is silence, and a floor from all of it would paint all of the passband bright),
 * else all of the view (null). */
export function floorBandOf(pass: [number, number] | null, loHz: number, hiHz: number): [number, number] | null {
  return pass && pass[1] - pass[0] < (hiHz - loHz) * 0.8 ? pass : null;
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
  /** The colours' span over FLOOR_DB, dB: RANGE_DB, or the band's strongest signals' (smoothed). */
  range: number;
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
  private top = NaN;
  private period = NaN;
  /** The last spectra (power), newest first; spectra since the last line; a period's start not yet on a line. */
  private recent: Float32Array[] = [];
  private since = 0;
  private pendingBoundary = false;

  constructor(
    private periodMs: number,
    private hop = 512,
    range: Range = FT_RANGE,
    private look: Look = FT_LOOK,
  ) {
    this.n = range.n;
    this.spec = new AudioSpectrum(range.n, FS, 'hann');
    // (the first spectrum a line at once; then every `every`th)
    this.since = look.every - 1;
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

  /** Audio in (with the UTC of its first sample, ms); each finished line to `out`. `tx`: the station's own
   * transmitted audio (its receiver muted): drawn against the floor and range the receiver's audio set, which it
   * leaves as they are, its strongest bin near the top of the colours (a clean tone's window skirts stay dark). */
  push(x: Float32Array, utcMs: number, out: (l: Line) => void, tx = false): void {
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
      const p = Math.floor((utcMs + (i * 1000) / FS) / this.periodMs);
      if (Number.isFinite(this.period) && p !== this.period) this.pendingBoundary = true;
      this.period = p;
      const pw = new Float32Array(this.bins);
      for (let k = 0; k < this.bins; k++) pw[k] = 10 ** (all[this.lo + k]! / 10);
      this.recent.unshift(pw);
      if (this.recent.length > this.look.avg) this.recent.length = this.look.avg;
      if (++this.since < this.look.every) continue;
      this.since = 0;
      const db = new Float32Array(this.bins);
      for (let k = 0; k < this.bins; k++) {
        let a = 0;
        for (const r of this.recent) a += r[k]!;
        db[k] = 10 * Math.log10(a / this.recent.length + 1e-30);
      }
      const band = Array.from(this.floorBand ? db.subarray(this.floorBand[0], this.floorBand[1]) : db.subarray(this.floorFrom)).sort((a, b) => a - b);
      const f = band[Math.floor(band.length * 0.25)]!;
      const peak = band[band.length - 1]!;
      // (digital silence, a muted receiver's, or the transmitted audio: the floor and range stay the band's; else
      // a few lines of silence would drag the floor hundreds of dB down, and the band come back painted bright)
      if (!tx && (f > SILENCE_DB || !Number.isFinite(this.floor))) {
        this.floor = Number.isFinite(this.floor) ? this.floor + 0.15 * (f - this.floor) : f;
        // (the strongest signals: the band's top 0.5 %, followed quickly up and slowly down)
        const t = band[Math.min(band.length - 1, Math.floor(band.length * 0.995))]! - this.floor;
        this.top = !Number.isFinite(this.top) ? t : t > this.top ? this.top + 0.3 * (t - this.top) : this.top + 0.02 * (t - this.top);
      }
      const range = Number.isFinite(this.top) ? Math.max(RANGE_DB, Math.min(RANGE_MAX_DB, this.top - FLOOR_DB)) : RANGE_DB;
      if (tx && Number.isFinite(this.floor)) {
        // (a gap in it, as at the ends: black; else its peak at 90 % of the colours)
        const shift = peak > SILENCE_DB ? this.floor + FLOOR_DB + 0.9 * range - peak : -Infinity;
        for (let k = 0; k < db.length; k++) db[k] = Math.max(this.floor - 20, db[k]! + shift);
      }
      const boundary = this.pendingBoundary;
      this.pendingBoundary = false;
      out({ db, span: this.span, first: this.first, floor: this.floor, range, boundary });
    }
  }
}

/** An FT window's lines for a period (ms): FT8's to half a minute; for FST4's longer ones slower and finer, as their
 * tones are longer and closer, so that a period is in view. */
export function ftLines(periodMs: number): FtWfLines {
  if (periodMs < 60_000) return new FtWfLines(periodMs);
  const n = periodMs > 120_000 ? 16384 : 8192;
  // (a hundred lines a period, or thereabouts, each from all of its audio)
  const every = Math.max(1, Math.round(periodMs / 60_000));
  return new FtWfLines(periodMs, 6000, { ...FT_RANGE, n }, { avg: every + 1, every });
}

/** FST4W's window's lines, `loHz` to `hiHz`: WSPR's for two minutes; slower and finer for the longer periods, in
 * steps the narrower signals need (1.5 Hz bins at 5 minutes and under, 0.7 Hz over). */
export function beaconLines(periodMs: number, loHz: number, hiHz: number): FtWfLines {
  const every = Math.max(1, Math.round(periodMs / 120_000));
  return new FtWfLines(periodMs, 6000, { n: periodMs > 300_000 ? 16384 : 8192, loHz, hiHz }, { avg: Math.max(3, every), every });
}

/** A line as `width` RGBA pixels (its range's low edge at the left, the high one at the right), coloured by `lut`
 * (256 RGBA) from FLOOR_DB over the floor (black: the noise) to the line's range over that; a period's first line as
 * a grey rule. */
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
    const t = Math.max(0, Math.min(1, (v - l.floor - FLOOR_DB) / l.range));
    const c = Math.round(t * 255) * 4;
    px[x * 4] = lut[c]!;
    px[x * 4 + 1] = lut[c + 1]!;
    px[x * 4 + 2] = lut[c + 2]!;
    px[x * 4 + 3] = 255;
  }
  return px;
}
