// A receiver's audio as the recogniser takes it, ported from the receiver project's speech-to-text (its pcm.js, and the polyphase
// resampler of its lib/dsp/resample.js): mixed to mono, resampled to 16 kHz (low-passed, so nothing above 8 kHz folds
// down into the speech), and in 100 ms pieces of 16-bit samples.

export const STT_RATE = 16000;
export const CHUNK_MS = 100;

function hannWindow(n: number): Float32Array {
  const w = new Float32Array(n);
  for (let i = 0; i < n; i++) w[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / (n - 1));
  return w;
}

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

/** L up, M down, between two whole rates. */
export function resampleRatio(inHz: number, outHz: number): { L: number; M: number } {
  const a = Math.round(inHz);
  const b = Math.round(outHz);
  const g = gcd(a, b);
  return { L: b / g, M: a / g };
}

const MAX_TAPS_PER_PHASE = 2048;

/** The low-pass (cut off at 45% of the lower rate) as L phases of `taps` each. */
export function designResampler(L: number, M: number): { phases: Float64Array[]; taps: number } {
  const lower = Math.min(1, L / M);
  const taps = Math.min(MAX_TAPS_PER_PHASE, Math.ceil(34 / lower) | 1);
  const N = L * taps;
  const fc = (0.45 * lower) / L;
  const win = hannWindow(N);
  const h = new Float64Array(N);
  const mid = (N - 1) / 2;
  let sum = 0;
  for (let i = 0; i < N; i++) {
    const x = i - mid;
    const sinc = x === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * x) / (Math.PI * x);
    h[i] = sinc * win[i]!;
    sum += h[i]!;
  }
  const phases: Float64Array[] = [];
  for (let p = 0; p < L; p++) {
    const ph = new Float64Array(taps);
    for (let j = 0; j < taps; j++) ph[j] = (h[p + j * L]! * L) / sum;
    phases.push(ph);
  }
  return { phases, taps };
}

/** One channel's resampler: its history and its place between the input's samples go from block to block. */
export class Resampler {
  private readonly buf: Float64Array;
  private pos = 0;
  private phase = 0;

  constructor(
    private readonly d: { phases: Float64Array[]; taps: number },
    readonly L: number,
    readonly M: number,
  ) {
    this.buf = new Float64Array(d.taps * 2);
  }

  reset(): void {
    this.buf.fill(0);
    this.pos = 0;
    this.phase = 0;
  }

  /** `n` of `input` into `out`: how many were written. */
  process(input: Float32Array, out: Float32Array, n: number): number {
    const { phases, taps } = this.d;
    const { L, M, buf } = this;
    let { pos, phase } = this;
    let m = 0;
    for (let k = 0; k < n; k++) {
      const x = input[k]!;
      buf[pos] = x;
      buf[pos + taps] = x;
      pos = pos + 1 === taps ? 0 : pos + 1;
      while (phase < L) {
        const h = phases[phase]!;
        let y = 0;
        // (the newest at pos + taps − 1: h[j] goes with the one j back)
        for (let j = 0; j < taps; j++) y += h[j]! * buf[pos + taps - 1 - j]!;
        out[m++] = y;
        phase += M;
      }
      phase -= L;
    }
    this.pos = pos;
    this.phase = phase;
    return m;
  }
}

/** The channels averaged into one (`out` used again when it's long enough). */
export function downmix(planes: Float32Array[], frames: number, out?: Float32Array | null): Float32Array {
  const n = Math.max(0, frames | 0);
  const dst = out && out.length >= n ? out : new Float32Array(n);
  if (!planes.length) {
    dst.fill(0, 0, n);
    return dst;
  }
  if (planes.length === 1) {
    dst.set(planes[0]!.subarray(0, n));
    return dst;
  }
  const k = 1 / planes.length;
  for (let i = 0; i < n; i++) {
    let s = 0;
    for (const p of planes) s += p[i] || 0;
    dst[i] = s * k;
  }
  return dst;
}

/** Samples (−1..1) as 16-bit, clamped (−1 is −32768, +1 is 32767: a full-scale sample never wraps round). */
export function floatToInt16(src: Float32Array, n = src.length): Int16Array {
  const dst = new Int16Array(n);
  for (let i = 0; i < n; i++) {
    let s = src[i]!;
    if (!(s === s)) s = 0; // NaN
    if (s > 1) s = 1;
    else if (s < -1) s = -1;
    dst[i] = s < 0 ? Math.round(s * 0x8000) : Math.round(s * 0x7fff);
  }
  return dst;
}

/** The channels' RMS, dBFS (−Infinity for silence). */
export function planesLevelDb(planes: Float32Array[], frames: number): number {
  const n = Math.max(0, frames | 0);
  if (!planes.length || !n) return -Infinity;
  let sum = 0;
  for (const p of planes) for (let i = 0; i < n; i++) sum += p[i]! * p[i]!;
  const rms = Math.sqrt(sum / (n * planes.length));
  return rms > 0 ? 20 * Math.log10(rms) : -Infinity;
}

/** Blocks in, 16 kHz 16-bit pieces of 100 ms out (each its own array: it's given away to the worker). A change of
 * input rate starts afresh, the part-filled piece dropped. */
export class Pcm16Batcher {
  private readonly onChunk: (pcm: Int16Array) => void;
  private readonly size: number;
  private readonly chunk: Float32Array;
  fill = 0;
  private inRate = 0;
  private resampler: Resampler | null = null;
  private mono: Float32Array | null = null;
  private scratch: Float32Array | null = null;

  constructor({ onChunk, outRate = STT_RATE, chunkMs = CHUNK_MS }: { onChunk: (pcm: Int16Array) => void; outRate?: number; chunkMs?: number }) {
    this.onChunk = onChunk;
    this.outRate = outRate;
    this.size = Math.max(1, Math.round((outRate * chunkMs) / 1000));
    this.chunk = new Float32Array(this.size);
  }
  private readonly outRate: number;

  reset(): void {
    this.fill = 0;
    this.resampler?.reset();
  }

  private rate(sampleRate: number): void {
    if (sampleRate === this.inRate && (this.resampler || sampleRate === this.outRate)) return;
    this.inRate = sampleRate;
    this.fill = 0;
    if (sampleRate === this.outRate) {
      this.resampler = null;
      return;
    }
    const { L, M } = resampleRatio(sampleRate, this.outRate);
    this.resampler = new Resampler(designResampler(L, M), L, M);
  }

  push(planes: Float32Array[], frames: number, sampleRate: number): void {
    const n = frames | 0;
    if (n <= 0 || !(sampleRate > 0)) return;
    this.rate(sampleRate);
    this.mono = downmix(planes, n, this.mono);
    let src = this.mono;
    let count = n;
    if (this.resampler) {
      const need = Math.ceil((n * this.resampler.L) / this.resampler.M) + 2;
      if (!this.scratch || this.scratch.length < need) this.scratch = new Float32Array(need);
      count = this.resampler.process(this.mono, this.scratch, n);
      src = this.scratch;
    }
    let i = 0;
    while (i < count) {
      const take = Math.min(this.size - this.fill, count - i);
      this.chunk.set(src.subarray(i, i + take), this.fill);
      this.fill += take;
      i += take;
      if (this.fill === this.size) {
        this.fill = 0;
        this.onChunk(floatToInt16(this.chunk, this.size));
      }
    }
  }
}
