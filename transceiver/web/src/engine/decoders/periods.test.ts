import { describe, expect, it } from 'vitest';
import { ANCHOR_MS, Cutter, hhmmss, type Period } from './periods';

const RATE = 12000;
const T0 = Date.UTC(2026, 11, 10, 13, 30, 0);

/** Feeds `seconds` of a ramp (sample k = its index from T0, so where each lands is checkable) in 20 ms blocks. */
function feed(c: Cutter, fromS: number, seconds: number, stamp: (ms: number, k: number) => number) {
  const per = RATE / 50;
  for (let b = 0; b < Math.round(seconds * 50); b++) {
    const k0 = Math.round(fromS * RATE) + b * per;
    const x = Float32Array.from({ length: per }, (_, i) => k0 + i);
    const ms = T0 + (k0 * 1000) / RATE;
    c.push(x, stamp(ms, b), false, ms + 300);
  }
}

describe('periods', () => {
  it('starts each period exactly on its boundary, by the stamps, through their jitter', () => {
    const got: Period[] = [];
    const c = new Cutter(15000, RATE, (p) => got.push(p));
    // starts 4.3 s into a period; later stamps wobble ±0.15 ms (the server's: tens of µs; the samples are counted
    // through it)
    feed(c, 4.3, 41, (ms, b) => (b === 0 ? ms : ms + (((b * 37) % 7) - 3) * 0.05));
    expect(got.map((p) => p.startMs - T0)).toEqual([0, 15000, 30000]);
    expect(got[0]!.fill).toBeCloseTo((15 - 4.3) / 15, 2);
    // every sample where it belongs: sample k at (k / RATE) s from T0
    const p = got[1]!;
    for (const i of [0, 1, 12345, 179999]) expect(p.samples[i]).toBe(15 * RATE + i);
    expect(c.stamped).toBe(true);
    expect(hhmmss(got[1]!.startMs)).toBe(133015);
  });

  it('follows the stamps when the count drifts from them (the radio clock 20 ppm off the server’s)', () => {
    // 20 ppm: 0.3 ms a period, 6 ms over 20 periods; the old 50 ms tolerance let it run 40 minutes before a resync
    const got: Period[] = [];
    const c = new Cutter(15000, RATE, (p) => got.push(p));
    const per = RATE / 50;
    const ppm = 20e-6;
    for (let b = 0; b < 50 * 300; b++) {
      const k0 = b * per;
      const ms = T0 + 13000 + ((k0 * 1000) / RATE) * (1 + ppm);
      c.push(Float32Array.from({ length: per }, (_, i) => k0 + i), ms, false, ms);
    }
    expect(got.length).toBe(19);
    for (const p of got) {
      // the sample at the period's start was taken this far from it (ms): within the anchor and one period's drift
      const k = p.samples[0]!;
      const at = 13000 + ((k * 1000) / RATE) * (1 + ppm);
      expect(Math.abs(at - (p.startMs - T0))).toBeLessThan(ANCHOR_MS + 0.35);
    }
  });

  it('skips a period that is mostly missing, and resyncs on a jump', () => {
    const got: Period[] = [];
    const c = new Cutter(7500, RATE, (p) => got.push(p));
    feed(c, 6, 3, (ms) => ms); // 1.5 s of the first FT4 period: too little
    feed(c, 9, 6.5, (ms) => ms); // the second, in full
    expect(got.map((p) => p.startMs - T0)).toEqual([7500]);
    expect(got[0]!.samples[0]).toBe(7.5 * RATE);
    // a gap of 3 s: the stamps say so, the samples land after it (15–15.5 s and 18.5–22.5 s: 60% of that period);
    // the next has 2 s before another gap: skipped
    got.length = 0;
    feed(c, 18.5, 6, (ms) => ms);
    feed(c, 30, 1, (ms) => ms);
    expect(got.map((p) => [p.startMs - T0, Math.round(p.fill * 100)])).toEqual([[15000, 60]]);
    expect(got[0]!.samples[Math.round(3.5 * RATE)]).toBe(18.5 * RATE);
    expect(got[0]!.samples[Math.round(2 * RATE)]).toBe(0);
  });

  it('without stamps, goes by the browser clock', () => {
    const got: Period[] = [];
    const c = new Cutter(15000, RATE, (p) => got.push(p));
    feed(c, 0, 16, () => NaN);
    expect(c.stamped).toBe(false);
    expect(got.length).toBe(1);
    // (the clock at arrival, less the block: 300 ms late here, as the browser sees it)
    expect(Math.abs(got[0]!.startMs - T0)).toBe(0);
  });

  it('never sticks on a boundary, wherever the stamps put the samples (a fraction of a sample off the grid)', () => {
    for (const frac of [0, 0.01, 0.0416, 0.0417, 0.05, 0.07, 0.083]) {
      const got: Period[] = [];
      const c = new Cutter(15000, RATE, (p) => got.push(p));
      for (let b = 0; b < 50 * 30; b++) {
        const ms = T0 + 13000 + b * 20 + frac;
        c.push(new Float32Array(240).fill(1), ms, false, ms);
      }
      expect(got.map((p) => p.startMs - T0)).toEqual([15000]);
      expect(got[0]!.fill).toBe(1);
    }
  });

  it('hands a period over at its decode point (WSJT-X: FT8 14.4 s), the rest of it left out', () => {
    const got: { p: Period; at: number }[] = [];
    let now = 0;
    const c = new Cutter(15000, RATE, (p) => got.push({ p, at: now }), 50 * 3456);
    const per = RATE / 50;
    for (let b = 0; b < 50 * 31; b++) {
      const k0 = b * per;
      const ms = T0 + (k0 * 1000) / RATE;
      now = ms + 20;
      c.push(Float32Array.from({ length: per }, (_, i) => k0 + i + 1), ms, false, now);
    }
    expect(got.map((g) => g.p.startMs - T0)).toEqual([0, 15000]);
    // emitted as the block holding 14.4 s came in, not at 15 s
    expect(got[0]!.at - T0).toBeCloseTo(14400, -2);
    expect(got[0]!.at - T0).toBeLessThan(14500);
    const s = got[1]!.p.samples;
    expect(s.length).toBe(180000);
    expect(s[50 * 3456 - 1]).toBe(15 * RATE + 50 * 3456);
    expect(s[50 * 3456]).toBe(0);
    expect(s[179999]).toBe(0);
    expect(got[1]!.p.fill).toBe(1);
  });
});
