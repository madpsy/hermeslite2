// A small audio spectrum analyser: the last N samples, Blackman-Harris windowed, radix-2 FFT, in dBFS (a full-scale
// sine reads 0 dB in its bin).

export class AudioSpectrum {
  private ring: Float32Array;
  private pos = 0;
  private win: Float32Array;
  private re: Float32Array;
  private im: Float32Array;
  private norm: number;
  private rev: Uint32Array;

  /** `window`: 4-term Blackman–Harris (−92 dB sidelobes: a weak signal beside a strong one) or Hann (half the
   * main lobe's width: close tones apart, as a decoder waterfall's FT8 tones 6.25 Hz apart). */
  constructor(
    readonly n = 4096,
    readonly fs = 48000,
    window: 'blackman-harris' | 'hann' = 'blackman-harris',
  ) {
    if (n & (n - 1)) throw new Error('n must be a power of two');
    this.ring = new Float32Array(n);
    this.win = new Float32Array(n);
    let sum = 0;
    for (let i = 0; i < n; i++) {
      const x = (2 * Math.PI * i) / (n - 1);
      this.win[i] = window === 'hann' ? 0.5 - 0.5 * Math.cos(x) : 0.35875 - 0.48829 * Math.cos(x) + 0.14128 * Math.cos(2 * x) - 0.01168 * Math.cos(3 * x);
      sum += this.win[i]!;
    }
    this.norm = 2 / sum;
    this.re = new Float32Array(n);
    this.im = new Float32Array(n);
    this.rev = new Uint32Array(n);
    const bits = Math.log2(n);
    for (let i = 0; i < n; i++) {
      let r = 0;
      for (let b = 0; b < bits; b++) r |= ((i >> b) & 1) << (bits - 1 - b);
      this.rev[i] = r;
    }
  }

  /** Samples in (every `stride`th from `offset`: one channel of interleaved audio). */
  push(x: Float32Array, stride = 1, offset = 0): void {
    for (let i = offset; i < x.length; i += stride) {
      this.ring[this.pos] = x[i]!;
      this.pos = (this.pos + 1) & (this.n - 1);
    }
  }

  /** The spectrum, n/2 bins of fs/n Hz, in dBFS. */
  db(out: Float32Array): void {
    const n = this.n;
    const { re, im, win, ring, rev } = this;
    for (let i = 0; i < n; i++) {
      const j = rev[i]!;
      re[j] = ring[(this.pos + i) & (n - 1)]! * win[i]!;
      im[j] = 0;
    }
    for (let size = 2; size <= n; size <<= 1) {
      const half = size >> 1;
      const step = (-2 * Math.PI) / size;
      for (let k = 0; k < half; k++) {
        const wr = Math.cos(step * k);
        const wi = Math.sin(step * k);
        for (let s = k; s < n; s += size) {
          const t = s + half;
          const xr = re[t]! * wr - im[t]! * wi;
          const xi = re[t]! * wi + im[t]! * wr;
          re[t] = re[s]! - xr;
          im[t] = im[s]! - xi;
          re[s]! += xr;
          im[s]! += xi;
        }
      }
    }
    const m = Math.min(out.length, n / 2);
    for (let i = 0; i < m; i++) {
      const p = Math.hypot(re[i]!, im[i]!) * this.norm;
      out[i] = 20 * Math.log10(p + 1e-9);
    }
  }
}
