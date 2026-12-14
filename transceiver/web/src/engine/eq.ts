// The EQ's response, as the server runs it (dsp::eq): RBJ cookbook low shelf, peak and high shelf biquads, and the
// graphic EQ's ten constant-Q bands solved for a true response at their centres. The client draws with this, so the
// curve on screen is the filter that runs.

export type Kind = 'peak' | 'lowShelf' | 'highShelf';
export interface Band {
  kind: Kind;
  freq: number;
  gain: number;
  q: number;
}

export const MAX_BANDS = 10;
export const MAX_GAIN = 18;
export const GRAPHIC_HZ = [63, 125, 250, 400, 630, 1000, 1600, 2500, 4000, 6300];
export const GRAPHIC_Q = 1.2;

type Coefs = [number, number, number, number, number, number]; // b0 b1 b2 a0 a1 a2

function coefs(b: Band, fs: number): Coefs {
  const f = Math.min(Math.max(b.freq, 1), 0.48 * fs);
  const w = (2 * Math.PI * f) / fs;
  const c = Math.cos(w);
  const s = Math.sin(w);
  const a = 10 ** (b.gain / 40);
  const al = s / (2 * b.q);
  if (b.kind === 'peak') return [1 + al * a, -2 * c, 1 - al * a, 1 + al / a, -2 * c, 1 - al / a];
  const sa = 2 * Math.sqrt(a) * al;
  if (b.kind === 'lowShelf')
    return [a * (a + 1 - (a - 1) * c + sa), 2 * a * (a - 1 - (a + 1) * c), a * (a + 1 - (a - 1) * c - sa), a + 1 + (a - 1) * c + sa, -2 * (a - 1 + (a + 1) * c), a + 1 + (a - 1) * c - sa];
  return [a * (a + 1 + (a - 1) * c + sa), -2 * a * (a - 1 + (a + 1) * c), a * (a + 1 + (a - 1) * c - sa), a + 1 - (a - 1) * c + sa, 2 * (a - 1 - (a + 1) * c), a + 1 - (a - 1) * c - sa];
}

/** One band's gain in dB at f. */
export function bandResponse(b: Band, f: number, fs = 48000): number {
  const [b0, b1, b2, a0, a1, a2] = coefs(b, fs);
  const w = (2 * Math.PI * f) / fs;
  const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const n = Math.hypot(b0 + b1 * c1 + b2 * c2, b1 * s1 + b2 * s2);
  const d = Math.hypot(a0 + a1 * c1 + a2 * c2, a1 * s1 + a2 * s2);
  return 20 * Math.log10(n / d);
}

export function response(bands: Band[], f: number, fs = 48000): number {
  let r = 0;
  for (const b of bands) r += bandResponse(b, f, fs);
  return r;
}

/** Gaussian elimination with partial pivoting. */
function solve(a: number[][], b: number[]): number[] | null {
  const n = b.length;
  for (let c = 0; c < n; c++) {
    let p = c;
    for (let r = c + 1; r < n; r++) if (Math.abs(a[r]![c]!) > Math.abs(a[p]![c]!)) p = r;
    if (Math.abs(a[p]![c]!) < 1e-12) return null;
    [a[c], a[p]] = [a[p]!, a[c]!];
    [b[c], b[p]] = [b[p]!, b[c]!];
    for (let r = c + 1; r < n; r++) {
      const f = a[r]![c]! / a[c]![c]!;
      for (let k = c; k < n; k++) a[r]![k]! -= f * a[c]![k]!;
      b[r]! -= f * b[c]!;
    }
  }
  const x = new Array<number>(n).fill(0);
  for (let r = n - 1; r >= 0; r--) {
    let s = 0;
    for (let k = r + 1; k < n; k++) s += a[r]![k]! * x[k]!;
    x[r] = (b[r]! - s) / a[r]![r]!;
  }
  return x;
}

/** The graphic EQ's faders as the bands that give that response (as the server solves them). */
export function graphicBands(faders: number[]): Band[] {
  const n = GRAPHIC_HZ.length;
  const t = GRAPHIC_HZ.map((_, i) => Math.max(-MAX_GAIN, Math.min(MAX_GAIN, Number.isFinite(faders[i]) ? faders[i]! : 0)));
  const mk = (g: number[]): Band[] => GRAPHIC_HZ.map((f, i) => ({ kind: 'peak', freq: f, gain: g[i]!, q: GRAPHIC_Q }));
  let g = t.slice();
  for (let it = 0; it < 4; it++) {
    const a: number[][] = [];
    for (let i = 0; i < n; i++) a.push(new Array<number>(n).fill(0));
    for (let j = 0; j < n; j++) {
      const gj = Math.abs(g[j]!) < 1 ? (g[j]! < 0 ? -1 : 1) : g[j]!;
      const band: Band = { kind: 'peak', freq: GRAPHIC_HZ[j]!, gain: gj, q: GRAPHIC_Q };
      for (let i = 0; i < n; i++) a[i]![j] = bandResponse(band, GRAPHIC_HZ[i]!) / gj;
    }
    const x = solve(a, t.slice());
    if (!x) break;
    g = x.map((v) => Math.max(-30, Math.min(30, v)));
  }
  return mk(g);
}

/** The bands that run, for either mode. */
export function running(bands: Band[], graphic: boolean): Band[] {
  return graphic ? graphicBands(bands.map((b) => b.gain)) : bands;
}

export function parametricFlat(): Band[] {
  return [
    { kind: 'lowShelf', freq: 100, gain: 0, q: 0.7 },
    { kind: 'peak', freq: 250, gain: 0, q: 1 },
    { kind: 'peak', freq: 700, gain: 0, q: 1 },
    { kind: 'peak', freq: 1500, gain: 0, q: 1 },
    { kind: 'peak', freq: 3000, gain: 0, q: 1 },
    { kind: 'highShelf', freq: 4500, gain: 0, q: 0.7 },
  ];
}

export function graphicFlat(): Band[] {
  return GRAPHIC_HZ.map((f) => ({ kind: 'peak', freq: f, gain: 0, q: GRAPHIC_Q }));
}

/** Faders reading what a parametric curve does at each centre (to the half dB): switching keeps the sound. */
export function toGraphic(bands: Band[]): Band[] {
  return GRAPHIC_HZ.map((f) => ({ kind: 'peak', freq: f, gain: Math.round(response(bands, f) * 2) / 2, q: GRAPHIC_Q }));
}
