// Test signals for the FT2 decoder: a band made up of transmissions (their tones, from the encoder's reference) and
// noise, the same samples every time, so that what the original program decodes in it can be kept (ft2/testdata).

export interface Tx {
  /** The 103 tones (0–3). */
  tones: string;
  /** The lowest tone, Hz; the start, s; the SNR in 2500 Hz, dB. */
  hz: number;
  at: number;
  snr: number;
}

const RATE = 12_000;
const NSPS = 288;

function erf(x: number): number {
  // (the series: x is under 4 here, and beyond that it's 1 to a double's last bits)
  if (Math.abs(x) > 4) return Math.sign(x);
  let term = x;
  let sum = x;
  for (let n = 1; Math.abs(term) > 1e-17; n++) {
    term *= (-x * x) / n;
    sum += term / (2 * n + 1);
  }
  return (2 / Math.sqrt(Math.PI)) * sum;
}

/** A transmission's audio at 12 kHz, peak 1: as the server's encoder makes it. */
export function wave(tones: string, hz: number): Float64Array {
  const step = new Float64Array((tones.length + 2) * NSPS).fill((2 * Math.PI * hz) / RATE);
  const c = Math.PI * Math.sqrt(2 / Math.LN2);
  for (let i = 0; i < 3 * NSPS; i++) {
    const t = (i + 1 - 1.5 * NSPS) / NSPS;
    const p = ((2 * Math.PI) / NSPS) * 0.5 * (erf(c * (t + 0.5)) - erf(c * (t - 0.5)));
    for (let j = 0; j < tones.length; j++) step[j * NSPS + i]! += p * Number(tones[j]);
  }
  const w = new Float64Array(step.length);
  let ph = 0;
  for (let i = 0; i < w.length; i++) {
    const ramp = i < NSPS ? i : i >= w.length - NSPS ? w.length - i : NSPS;
    w[i] = Math.sin(ph) * (0.5 - 0.5 * Math.cos((Math.PI * ramp) / NSPS));
    ph = (ph + step[i]!) % (2 * Math.PI);
  }
  return w;
}

/** `seconds` of the band, as 16-bit samples: noise of 300 rms and the transmissions over it. */
export function band(seconds: number, txs: readonly Tx[], seed = 1): Int16Array {
  let s = seed >>> 0;
  const rnd = () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const x = new Float64Array(seconds * RATE);
  for (let i = 0; i < x.length; i += 2) {
    const r = Math.sqrt(-2 * Math.log(1 - rnd()));
    const a = 2 * Math.PI * rnd();
    x[i] = r * Math.cos(a);
    x[i + 1] = r * Math.sin(a);
  }
  for (const t of txs) {
    // (the noise is over 6000 Hz: its power in 2500 is 2500/6000 of 1; a sine's is half its amplitude squared)
    const a = Math.sqrt((2 * 2500) / 6000) * 10 ** (t.snr / 20);
    const w = wave(t.tones, t.hz);
    const from = Math.round(t.at * RATE);
    for (let i = Math.max(0, -from); i < w.length && from + i < x.length; i++) x[from + i]! += a * w[i]!;
  }
  return Int16Array.from(x, (v) => Math.max(-32768, Math.min(32767, Math.round(v * 300))));
}
