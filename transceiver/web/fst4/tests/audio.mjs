// The decoders' test audio (src/engine/decoders/fst4wasm.test.ts; golden.mjs, which gave the same to WSJT-X's jt9):
// a period at 12 kHz, 16 bits: Gaussian noise, and signals of 160 tones each, their frequency smoothed from tone to
// tone as WSJT-X's (BT 2), at an SNR in 2500 Hz. All from a seed, so that it's the same every time.

const SAMPLES_PER_SYMBOL = { 15: 720, 30: 1680, 60: 3888, 120: 8200, 300: 21504, 900: 66560, 1800: 134400 };
const RMS = 100;

/** Uniform in (0, 1): Park and Miller's. */
function uniform(seed) {
  let x = seed;
  return () => (x = (x * 48271) % 2147483647) / 2147483647;
}

/** One case's samples. signals: { tones ("0123..."), hz (the lowest tone), dt (s from the nominal start), snr (dB) } */
export function audio({ period, seed, signals }) {
  const u = uniform(seed);
  const n = period * 12000;
  const x = new Float64Array(n);
  for (let i = 0; i < n; i += 2) {
    const r = RMS * Math.sqrt(-2 * Math.log(u()));
    const a = 2 * Math.PI * u();
    x[i] = r * Math.cos(a);
    x[i + 1] = r * Math.sin(a);
  }
  const sps = SAMPLES_PER_SYMBOL[period];
  for (const s of signals) {
    const tones = [...s.tones].map(Number);
    const from = Math.round((s.dt + (period === 15 ? 0.5 : 1)) * 12000);
    // (the noise's power is in 6000 Hz)
    const amp = RMS * Math.sqrt(2 * (2500 / 6000) * 10 ** (s.snr / 10));
    let phase = 0;
    for (let k = 0; k < sps * tones.length; k++) {
      const at = k / sps;
      const i = Math.floor(at);
      // (a raised cosine a quarter of a symbol either side of each change of tone)
      const e = at - i;
      const next = e > 0.75 ? tones[i + 1] : e < 0.25 ? tones[i - 1] : undefined;
      const w = next === undefined ? 0 : (1 - Math.sin(2 * Math.PI * Math.min(e, 1 - e))) / 2;
      const tone = tones[i] + w * ((next ?? 0) - tones[i]);
      const j = from + k;
      if (j >= 0 && j < n) x[j] += amp * Math.sin(phase);
      phase = (phase + (2 * Math.PI * (s.hz + (tone * 12000) / sps)) / 12000) % (2 * Math.PI);
    }
  }
  return Int16Array.from(x, (v) => Math.max(-32768, Math.min(32767, Math.round(v))));
}
