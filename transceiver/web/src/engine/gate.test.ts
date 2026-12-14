// The same cases, with the same timings, as the server's (dsp::gate tests): the page's detector is VOX's view of
// the gate, so it has to open and close where the server's does.

import { describe, expect, it } from 'vitest';
import { GateDetector, type GateDetect } from './gate';

const RATE = 48_000;
const on: GateDetect = { on: true, thresholdDb: -40, holdMs: 100, micGainDb: 0 };

const sine = (db: number, n: number, from = 0) => Float32Array.from({ length: n }, (_, i) => 10 ** (db / 20) * Math.sin((2 * Math.PI * 1000 * (from + i)) / RATE));

function run(g: GateDetector, x: Float32Array, s: GateDetect) {
  const frames: { any: boolean; open: boolean; level: number }[] = [];
  for (let i = 0; i < x.length; i += 960) {
    g.update(x.subarray(i, i + 960), s);
    frames.push({ any: g.anyOpen, open: g.open, level: g.level });
  }
  return frames;
}

describe('noise gate detector (VOX’s view of the server’s gate)', () => {
  it('closed under the threshold, open over it, reading the level', () => {
    const g = new GateDetector();
    expect(run(g, sine(-55, 9600), on).at(-1)).toMatchObject({ any: false });
    const f = run(g, sine(-20, 9600, 9600), on).at(-1)!;
    expect(f.any).toBe(true);
    expect(f.level).toBeCloseTo(-20, 0);
  });

  it('holds, then closes: open 120 ms into the silence, closed by 140 (as the server)', () => {
    const g = new GateDetector();
    run(g, sine(-20, 4800), on);
    const after = run(g, new Float32Array(9600), on);
    expect(after[5]!.any).toBe(true);
    expect(after[7]!.any).toBe(false);
  });

  it('hysteresis, and the voice band only', () => {
    const s = { ...on, holdMs: 0 };
    const g = new GateDetector();
    run(g, sine(-38, 2400), s);
    expect(run(g, sine(-42, 24000, 2400), s).every((f) => f.any)).toBe(true);
    run(g, sine(-46, 24000, 26400), s);
    expect(g.open).toBe(false);
    const rumble = Float32Array.from({ length: 9600 }, (_, i) => 0.03 * Math.sin((2 * Math.PI * 40 * i) / RATE));
    const r = new GateDetector();
    run(r, rumble, on);
    expect(r.open).toBe(false);
  });

  it('sees the mic after the mic gain, as the server’s chain does', () => {
    const g = new GateDetector();
    // −50 dBFS at the mic, +20 dB of mic gain: −30 in the chain, over a −40 threshold.
    expect(run(g, sine(-50, 4800), { ...on, micGainDb: 20 }).at(-1)!.any).toBe(true);
    expect(run(new GateDetector(), sine(-50, 4800), on).at(-1)!.any).toBe(false);
  });

  it('off: always open (VOX unaffected)', () => {
    expect(run(new GateDetector(), new Float32Array(1920), { ...on, on: false }).every((f) => f.any)).toBe(true);
  });
});
