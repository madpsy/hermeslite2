// The FST4 and FST4W decoders as built (web/fst4/), held to what WSJT-X's own jt9 makes of the same files
// (fst4/tests/golden.json): every decode, in its order, with WSJT-X's own figures for it, as jt9 prints them.

// @ts-expect-error (no Node types here; the tests run in it)
import { createHash } from 'node:crypto';
// @ts-expect-error (no Node types here; the tests run in it)
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { Fst4Decoder, type Fst4Ask, type Fst4Module, type Fst4Raw } from './fst4wasm';

const dir = new URL('../../../fst4/', import.meta.url).href;
const { audio } = (await import(/* @vite-ignore */ `${dir}tests/audio.mjs`)) as { audio: (c: { period: number; seed: number; signals: object[] }) => Int16Array<ArrayBuffer> };
const module = await ((await import(/* @vite-ignore */ `${dir}fst4.mjs`)) as { default: () => Promise<Fst4Module> }).default();

interface Golden {
  tones: Record<string, string>;
  sets: (Fst4Ask & { periods: { seed: number; signals: { text: string }[]; sha256: string; jt9: string[] }[] })[];
}
const golden = JSON.parse(readFileSync(new URL('tests/golden.json', dir), 'utf8')) as Golden;

const samples = (period: number, p: Golden['sets'][0]['periods'][0]) => audio({ period, seed: p.seed, signals: p.signals.map((s) => ({ ...s, tones: golden.tones[s.text] })) });
/** As jt9 reads a file: whole blocks of 3456 samples. */
const heard = (x: Int16Array) => Float32Array.from(x.subarray(0, x.length - (x.length % 3456)), (v) => v / 32768);

/** A decode as jt9 writes it to fst4_decodes.dat. */
function line(d: Fst4Raw): string {
  const f = d.figures.split(' ').map(Number);
  const i = (k: number, w: number) => String(k).padStart(w);
  const r = (x: number, w: number, n: number) => x.toFixed(n).padStart(w);
  return `${i(f[0]!, 4)}${i(f[1]!, 3)}  8${i(d.ap, 3)}${i(f[2]!, 3)}  0${i(f[3]!, 3)}${i(f[4]!, 4)}${i(f[5]!, 4)}${i(f[6]!, 4)}${r(f[7]!, 6, 1)}${i(f[8]!, 4)}${r(f[9]!, 6, 1)}${r(f[10]!, 9, 2)}${r(f[11]!, 6, 1)}${r(d.dt, 6, 2)}${r(d.freq, 7, 1)}  0.000 ${d.message}`;
}

const name = (s: Golden['sets'][0]) => `${s.kind}, ${s.period} s, depth ${s.depth}${s.kind === 'fst4' && s.progress ? `, with ${s.theirs}` : ''}`;

describe('the decoders find what jt9 finds, with its figures', () => {
  it.each(golden.sets.map((s) => [name(s), s] as const))('%s', (_, s) => {
    const dec = new Fst4Decoder(module);
    for (const p of s.periods) {
      const x = samples(s.period, p);
      expect(createHash('sha256').update(new Uint8Array(x.buffer)).digest('hex')).toBe(p.sha256);
      expect(dec.decode(heard(x), s).map(line)).toEqual(p.jt9);
    }
    dec.free();
  });
});

describe('what a decoder keeps', () => {
  const w = golden.sets.find((s) => s.kind === 'fst4w' && s.periods.length === 2)!;
  const [first, second] = w.periods as [Golden['sets'][0]['periods'][0], Golden['sets'][0]['periods'][0]];

  it('FST4W’s stations and hashed calls go over to another decoder, which then decodes as the one that heard them', () => {
    const a = new Fst4Decoder(module);
    a.decode(heard(samples(w.period, first)), w);
    const b = new Fst4Decoder(module);
    expect(b.load(a.save())).toBe(true);
    a.free();
    expect(b.decode(heard(samples(w.period, second)), w).map(line)).toEqual(second.jt9);
    b.free();
  });

  it('without them, the hashed call isn’t known, nor the weak station found', () => {
    const c = new Fst4Decoder(module);
    expect(c.decode(heard(samples(w.period, second)), w).map((d) => d.message)).toEqual(['<...> FK52UD']);
    c.free();
  });

  it('what isn’t one’s is not taken', () => {
    const c = new Fst4Decoder(module);
    expect(c.load('call K1ABC FN42\nnonsense here')).toBe(false);
    c.free();
  });
});

describe('an odd period', () => {
  const s = golden.sets[0]!;
  it('silence is nothing; a short one is what there is of it', () => {
    const d = new Fst4Decoder(module);
    expect(d.decode(new Float32Array(15 * 12000), s)).toEqual([]);
    expect(d.decode(new Float32Array(0), s)).toEqual([]);
    // (as cut by the page: at the decode point)
    expect(d.decode(heard(samples(15, s.periods[0]!)).slice(0, 39 * 3456), s).map((r) => r.message)).toEqual(s.periods[0]!.jt9.map((l) => l.split(' 0.000 ')[1]));
    d.free();
  });
});
