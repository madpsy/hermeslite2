// 48 kHz to a quarter (12 kHz) for a decoder: a windowed-sinc low-pass (Blackman, 4.8 kHz) and every fourth sample,
// streamed (its history carried from block to block, so blocks of any length join without a seam). Decimate is the
// same for any whole factor (RADE's 8 kHz: a sixth).

export class Decimate {
  private readonly h: Float32Array;
  private hist: Float32Array;
  /** Where in the next block the next output sample falls. */
  private phase = 0;

  constructor(
    readonly factor: number,
    taps: number,
    cutoffHz: number,
    rate = 48000,
  ) {
    const h = new Float32Array(taps);
    const fc = cutoffHz / rate;
    const m = taps - 1;
    let sum = 0;
    for (let i = 0; i < taps; i++) {
      const x = i - m / 2;
      const sinc = x === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * x) / (Math.PI * x);
      const w = 0.42 - 0.5 * Math.cos((2 * Math.PI * i) / m) + 0.08 * Math.cos((4 * Math.PI * i) / m);
      h[i] = sinc * w;
      sum += h[i]!;
    }
    for (let i = 0; i < taps; i++) h[i]! /= sum;
    this.h = h;
    this.hist = new Float32Array(taps - 1);
  }

  /** The filter's delay, in output samples. */
  get delay(): number {
    return (this.h.length - 1) / 2 / this.factor;
  }

  process(x: Float32Array): Float32Array {
    const n = this.h.length;
    const buf = new Float32Array(this.hist.length + x.length);
    buf.set(this.hist);
    buf.set(x, this.hist.length);
    const f = this.factor;
    const out = new Float32Array(Math.max(0, Math.ceil((x.length - this.phase) / f)));
    let k = 0;
    let j = this.phase;
    for (; j < x.length; j += f) {
      let acc = 0;
      const e = j + n - 1;
      for (let i = 0; i < n; i++) acc += this.h[i]! * buf[e - i]!;
      out[k++] = acc;
    }
    this.phase = j - x.length;
    this.hist = buf.slice(buf.length - (n - 1));
    return k === out.length ? out : out.subarray(0, k);
  }

  reset(): void {
    this.hist.fill(0);
    this.phase = 0;
  }
}

export class Decimate4 extends Decimate {
  constructor(taps = 95, cutoffHz = 4800, rate = 48000) {
    super(4, taps, cutoffHz, rate);
  }
}

/** 48 kHz to RADE's 8 kHz: flat to past its signal's top (2250 Hz, and 100 Hz off), 4 kHz and up gone. */
export function decimate6(): Decimate {
  return new Decimate(6, 191, 3300);
}

/** Interleaved audio to mono (the channels' mean). */
export function mono(x: Float32Array, channels: number): Float32Array {
  if (channels <= 1) return x;
  const n = Math.floor(x.length / channels);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    let s = 0;
    for (let c = 0; c < channels; c++) s += x[i * channels + c]!;
    out[i] = s / channels;
  }
  return out;
}
