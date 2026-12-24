// The page's way into the FST4 and FST4W decoders: a receiver's 48 kHz audio, as it comes, to the decodes a window
// and everything else that follows a decoder see.

// @ts-expect-error (no Node types here; the tests run in it)
import { readFileSync } from 'node:fs';
import { describe, expect, it, vi } from 'vitest';
import { Fst4Instance, Fst4wInstance, fst4wParts } from './fst4';
import type { Fst4Runner } from './fst4pool';
import { Fst4Decoder, type Fst4Ask, type Fst4Module } from './fst4wasm';
import { fst4wSpec, ftSpec } from './spec';

vi.stubGlobal('localStorage', { getItem: (k: string) => (k === 'hl2trx.station' ? JSON.stringify({ call: 'M0ABC', locator: 'IO91' }) : null), setItem: () => {} });

const dir = new URL('../../../fst4/', import.meta.url).href;
const { audio } = (await import(/* @vite-ignore */ `${dir}tests/audio.mjs`)) as { audio: (c: object) => Int16Array };
const module = await ((await import(/* @vite-ignore */ `${dir}fst4.mjs`)) as { default: () => Promise<Fst4Module> }).default();
const golden = JSON.parse(readFileSync(new URL('tests/golden.json', dir), 'utf8')) as {
  tones: Record<string, string>;
  sets: { kind: string; period: number; periods: { seed: number; signals: { text: string; hz: number; snr: number; dt: number }[] }[] }[];
};

/** A runner that decodes here, and keeps what it was asked and given. */
function here() {
  const dec = new Fst4Decoder(module);
  const got: { ask: Fst4Ask; samples: Float32Array }[] = [];
  const run = { decode: async (ask: Fst4Ask, samples: Float32Array) => (got.push({ ask, samples }), { decodes: dec.decode(samples, ask), ms: 1 }), stop: () => dec.free() };
  return { got, make: () => run as unknown as Fst4Runner };
}

/** 12 kHz to the 48 kHz a receiver's audio comes at (a windowed sinc). */
function up(x: Int16Array): Float32Array {
  const T = 24;
  const h = Array.from({ length: 8 * T + 1 }, (_, i) => {
    const t = (i - 4 * T) / 4;
    return (t === 0 ? 1 : Math.sin(Math.PI * t) / (Math.PI * t)) * (0.5 + 0.5 * Math.cos((Math.PI * t) / T));
  });
  const y = new Float32Array(x.length * 4);
  for (let i = 0; i < y.length; i++) {
    const c = Math.floor(i / 4);
    for (let k = Math.max(0, c - T); k <= Math.min(x.length - 1, c + T); k++) y[i]! += (x[k]! / 32768) * (h[i - 4 * k + 4 * T] ?? 0);
  }
  return y;
}
const set = (kind: string, period: number) => golden.sets.find((s) => s.kind === kind && s.period === period)!;
const period = (s: ReturnType<typeof set>, k = 0) => ({ period: s.period, seed: s.periods[k]!.seed, signals: s.periods[k]!.signals.map((g) => ({ ...g, tones: golden.tones[g.text] })) });
/** A period after one of noise, at 48 kHz: the last of that, then it. */
function after(p: ReturnType<typeof period>, seconds: number): Float32Array {
  const noise = audio({ period: p.period, seed: 99, signals: [] });
  const x = new Int16Array(seconds * 12000 + p.period * 12000);
  x.set(noise.subarray(noise.length - seconds * 12000));
  x.set(audio(p), seconds * 12000);
  return up(x);
}
/** Fed to a decoder in the blocks audio comes in (20 ms), from `utc` on. */
function feed(d: Fst4Instance | Fst4wInstance, x: Float32Array, utc: number, from = 0): void {
  for (let i = 0; i < x.length; i += 960) d.feed(x.subarray(i, i + 960), 1, utc + i / 48, from === 0 && i === 0);
}
const T = Date.UTC(2026, 11, 10, 12);

describe('an FST4 decoder on a receiver', () => {
  it('decodes a period at its point, as the FT window and the QSO take them', async () => {
    const r = here();
    const d = new Fst4Instance(1, ftSpec('fst4-15'), () => 474_200, r.make);
    d.aim({ rxHz: 1200, progress: 2, dxCall: 'G4ABC' });
    const told: number[] = [];
    d.onDecodes((_, p) => told.push(p));
    feed(d, after(period(set('fst4', 15)), 4), T - 4000);
    await vi.waitFor(() => expect(told).toEqual([T]));
    expect(r.got).toHaveLength(1);
    expect(r.got[0]!.ask).toEqual({ kind: 'fst4', period: 15, depth: 3, lo: 300, hi: 2700, rx: 1200, progress: 2, mine: 'M0ABC', theirs: 'G4ABC' });
    const got = d.get().decodes;
    expect(got.map((x) => [x.message, x.snr, Math.round(x.freq), x.mode, x.dialHz, x.periodMs, x.lowConfidence])).toEqual([
      ['W9XYZ G4ABC -15', -18, 1200, 'fst4-15', 474_200, T, false],
      ['CQ K1ABC FN42', -10, 800, 'fst4-15', 474_200, T, false],
      ['G4ABC W9XYZ RR73', -17, 2101, 'fst4-15', 474_200, T, false],
    ]);
    // (what the page's filter adds is within a hundredth of a second)
    expect(got.map((x) => Math.round(x.dt * 50) / 50)).toEqual([0.6, 0.1, -0.3]);
    d.stop();
  });

  it('retuned in a period: that one isn’t decoded', () => {
    const r = here();
    let dial = 474_200;
    const d = new Fst4Instance(1, ftSpec('fst4-15'), () => dial, r.make);
    const x = new Float32Array(48000 * 8).fill(0.01);
    feed(d, x, T);
    dial = 136_000;
    feed(d, x, T + 8000, 1);
    expect(r.got).toHaveLength(0);
    d.stop();
  });

  it('another period: cut to that one from then on', () => {
    const r = here();
    const d = new Fst4Instance(1, ftSpec('fst4-15'), () => 474_200, r.make);
    d.setSpec(ftSpec('fst4-30'));
    expect(d.mode).toBe('fst4-30');
    feed(d, new Float32Array(48000 * 30).fill(0.01), T);
    expect(r.got.map((g) => [g.ask.period, g.samples.length])).toEqual([[30, expect.any(Number)]]);
    d.stop();
  });
});

describe('an FST4W decoder on a receiver', () => {
  it('gives each station’s call, locator and power', async () => {
    const r = here();
    const d = new Fst4wInstance(1, fst4wSpec(120), () => 474_200, r.make);
    feed(d, after(period(set('fst4w', 120)), 10), T - 10_000);
    await vi.waitFor(() => expect(d.get().decodes).toHaveLength(2));
    expect(r.got[0]!.ask).toEqual({ kind: 'fst4w', period: 120, depth: 3, rx: 1500, tol: 100, mine: 'M0ABC' });
    expect(d.get().decodes.map(({ call, grid, dbm, snr, period }) => ({ call, grid, dbm, snr, period }))).toEqual([
      { call: 'K1ABC', grid: 'FN42', dbm: 37, snr: -28, period: 120 },
      { call: 'PJ4/K1ABC', grid: '', dbm: 37, snr: -28, period: 120 },
    ]);
    d.stop();
  }, 30_000);
  it('reads the three kinds of message', () => {
    expect(fst4wParts('K1ABC FN42 37')).toEqual({ call: 'K1ABC', grid: 'FN42', dbm: 37 });
    expect(fst4wParts('PJ4/K1ABC 0')).toEqual({ call: 'PJ4/K1ABC', grid: '', dbm: 0 });
    expect(fst4wParts('<...> FK52UD')).toEqual({ call: '<...>', grid: 'FK52UD', dbm: null });
  });
});
