// Audio up to 48 kHz: the receive audio from the server's rates (audio.ts), RADE's 16 kHz speech (rade/radeworker.ts).

/** Upsample by an integer factor with a Kaiser-windowed sinc (polyphase), keeping state across blocks. */
export class Interpolator {
  private phases: Float32Array[];
  private hist: Float32Array;
  constructor(
    readonly factor: number,
    private taps = 32,
  ) {
    const beta = 8;
    const i0 = (x: number) => {
      let s = 1,
        t = 1;
      for (let k = 1; k < 40; k++) {
        t *= (x * x) / (4 * k * k);
        s += t;
      }
      return s;
    };
    const total = taps * factor;
    const h = new Float64Array(total);
    const mid = (total - 1) / 2;
    const fc = 0.5 / factor; // cut-off at the input's Nyquist, as a fraction of the output rate
    for (let i = 0; i < total; i++) {
      const t = i - mid;
      const sinc = t === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * t) / (Math.PI * t);
      const r = (2 * i) / (total - 1) - 1;
      h[i] = sinc * (i0(beta * Math.sqrt(Math.max(0, 1 - r * r))) / i0(beta)) * factor;
    }
    this.phases = [];
    for (let p = 0; p < factor; p++) {
      const ph = new Float32Array(taps);
      for (let k = 0; k < taps; k++) ph[k] = h[k * factor + p]!;
      this.phases.push(ph);
    }
    this.hist = new Float32Array(taps);
  }
  process(x: Float32Array): Float32Array {
    const { factor, taps } = this;
    const out = new Float32Array(x.length * factor);
    const buf = new Float32Array(taps - 1 + x.length);
    buf.set(this.hist.subarray(1), 0);
    buf.set(x, taps - 1);
    for (let n = 0; n < x.length; n++) {
      for (let p = 0; p < factor; p++) {
        const ph = this.phases[p]!;
        let acc = 0;
        for (let k = 0; k < taps; k++) acc += buf[n + taps - 1 - k]! * ph[k]!;
        out[n * factor + p] = acc;
      }
    }
    this.hist.set(buf.subarray(buf.length - taps));
    return out;
  }
}
