// The FT2 decoder as built (web/ft2/ft2.wasm), against the original program's own on the same samples: the same decodes
// from the same windows, one after another through one decoder (it remembers what it heard).

// @ts-expect-error (no Node types here; the tests run in it)
import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import { band, wave, type Tx } from './ft2scene';
import type { Ft2Raw } from './ft2';

interface Module {
  decode(samples: Float32Array, options: object): (Ft2Raw & { quality: number })[];
  reset(): void;
}
const DIR = new URL('../../../ft2/', import.meta.url);
/** W9XYZ <PJ4/K1ABC> -08, from the original's encoder. */
const COMPOUND = '0132101312123203021033330122222011023033011023113231200000300312312310200033112223103030000330032203201';
/** PJ4/K1ABC <W9XYZ> RR73. */
const TO_COMPOUND = '0132323110233030011201023132320221023211323100301031233101111233212310333322121221013211211112003123201';
const load = async (): Promise<Module> => (await import(/* @vite-ignore */ new URL('ft2.mjs', DIR).href)).default({ printErr: () => {}, wasmBinary: readFileSync(new URL('ft2.wasm', DIR)) });

interface Golden {
  t0: number;
  seconds: number;
  seed: number;
  txs: (Tx & { message: string })[];
  windows: { endMs: number; opts: object; decodes: [number, number, number, number, number, string][] }[];
  /** Windows of weak signals (which of `txs`, Hz, s, dB) where what's decoded hangs on the order equal reliabilities
   *  are sorted in (compat/gnu_order.hpp). */
  ties: { seed: number; txs: [number, number, number, number][]; decodes: [number, number, number, number, number, string][] }[];
}
const G = JSON.parse(readFileSync(new URL('testdata/golden.json', DIR), 'utf8')) as Golden;
const pcm = band(G.seconds, G.txs, G.seed);
const at = (endMs: number) => Float32Array.from(pcm.subarray((endMs - 3750) * 12, endMs * 12), (v) => v / 32768);
const run = (m: Module) => G.windows.map((w) => m.decode(at(w.endMs), { ...w.opts, time: G.t0 + w.endMs }));

it('decodes what the original does, window after window', async () => {
  const m = await load();
  const got = run(m);
  G.windows.forEach((w, i) => {
    expect(got[i]!.map((d) => [d.message, d.snr, d.ap])).toEqual(w.decodes.map((d) => [d[5], d[0], d[3]]));
    got[i]!.forEach((d, k) => {
      const [, dt, freq, , quality] = w.decodes[k]!;
      expect(Math.abs(d.dt - dt)).toBeLessThan(1e-3);
      expect(Math.abs(d.freq - freq)).toBeLessThan(0.05);
      expect(Math.abs(d.quality - quality)).toBeLessThan(0.01);
    });
  });
  // (all of it heard once or more is really there)
  const sent = new Set(G.txs.map((t) => t.message));
  for (const d of got.flat()) expect(sent).toContain(d.message);
  // what was forgotten is as if never heard: the same again as the first time
  m.reset();
  expect(run(m)).toEqual(got);
}, 120_000);

it('sorts equals as the original does: the same weak signals heard, and the same missed', async () => {
  const m = await load();
  for (const w of G.ties) {
    const s = band(3.75, w.txs.map(([k, hz, from, snr]) => ({ tones: G.txs[k]!.tones, hz, at: from, snr })), w.seed);
    m.reset();
    const got = m.decode(Float32Array.from(s, (v) => v / 32768), { time: G.t0, depth: 3, freqLow: 200, freqHigh: 3200 });
    expect(got.map((d) => [d.message, d.snr])).toEqual(w.decodes.map((d) => [d[5], d[0]]));
  }
}, 60_000);

it('reads a compound call’s hash when it’s given the call (the original throws the message away)', async () => {
  const m = await load();
  const x = wave(COMPOUND, 1500);
  const s = new Float32Array(45_000);
  x.forEach((v, i) => (s[3600 + i] = 0.2 * v));
  const say = (time: number, o: object) => m.decode(s, { time, myCall: 'W9XYZ', hisCall: 'PJ4/K1ABC', ...o }).map((d) => d.message);
  expect(say(1, {})).toEqual([]);
  expect(say(100_000, { hashCalls: ['YW18FIFA', 'PJ4/K1ABC'] })).toEqual(['W9XYZ <PJ4/K1ABC> -08']);
  expect(say(200_000, { hashCalls: ['YW18FIFA'] })).toEqual([]);
  expect(say(300_000, {})).toEqual([]);
  // (and to a station whose own call it is, the other's hash)
  s.fill(0);
  wave(TO_COMPOUND, 1500).forEach((v, i) => (s[3600 + i] = 0.2 * v));
  const mine = { myCall: 'PJ4/K1ABC', hisCall: 'W9XYZ' };
  expect(say(400_000, mine)).toEqual([]);
  expect(say(500_000, { ...mine, hashCalls: ['W9XYZ'] })).toEqual(['PJ4/K1ABC <W9XYZ> RR73']);
}, 60_000);

it('hears nothing in silence, in noise, or in samples that are no numbers; and goes on after', async () => {
  const m = await load();
  expect(m.decode(new Float32Array(45_000), { time: 1 })).toEqual([]);
  expect(m.decode(new Float32Array(0), { time: 2 })).toEqual([]);
  expect(m.decode(new Float32Array(45_000).fill(NaN), { time: 3 })).toEqual([]);
  expect(m.decode(Float32Array.from(band(4, [], 7).subarray(0, 45_000), (v) => v / 32768), { time: 4 })).toEqual([]);
  // options out of range, or not there: brought into it
  const x = wave(G.txs[0]!.tones, 1500);
  const s = new Float32Array(45_000);
  x.forEach((v, i) => (s[3600 + i] = 0.2 * v));
  const d = m.decode(s, { time: 5, depth: 99, freqLow: -5, freqHigh: 1e9, qsoProgress: 12, myCall: 'A CALL FAR TOO LONG FOR IT' });
  expect(d.map((v) => v.message)).toEqual(['CQ K1ABC FN42']);
  expect(d[0]!.dt + 0.5).toBeCloseTo(0.32, 1);
  expect(d[0]!.freq).toBeCloseTo(1500, 0);
}, 60_000);
