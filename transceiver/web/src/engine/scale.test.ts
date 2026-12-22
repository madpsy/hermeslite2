import { describe, expect, it } from 'vitest';
import * as Sc from './scale';

describe('frequency ticks', () => {
  it('puts majors about 90 px apart at a round step, minors between', () => {
    const { ticks, step } = Sc.freqTicks(0, 30e6 / 1000, 1000);
    expect(step).toBe(5e6);
    expect(ticks.filter((t) => t.major).map((t) => t.hz)).toEqual([0, 5e6, 10e6, 15e6, 20e6, 25e6, 30e6]);
    expect(ticks.filter((t) => !t.major).length).toBe(24);
    expect(Sc.formatHz(7.074e6, 1e3)).toBe('7.074');
  });
});

describe('the band plan strip', () => {
  const segs = [
    { kind: 'cw' as const, lo: 7.0e6, hi: 7.04e6 },
    { kind: 'phone' as const, lo: 7.06e6, hi: 7.2e6 },
  ];
  it('draws the segments in view, cutting out where no TX band covers', () => {
    const s = Sc.segmentStrip(segs, [[7.0e6, 7.1e6]], 7.0e6, 1e3, 300);
    expect(s).toEqual([
      { a: 0, b: 40, kind: 'cw' },
      { a: 60, b: 200, kind: 'phone' },
      { a: 100, b: 200, kind: 'dim' },
    ]);
    expect(Sc.segmentStrip(segs, [], 8e6, 1e3, 300)).toEqual([]);
  });
});

describe('band names', () => {
  const bands = [
    { name: '40', lo: 7.0e6, hi: 7.2e6, segments: [] },
    { name: '30', lo: 10.1e6, hi: 10.15e6, segments: [] },
    { name: '20', lo: 14.0e6, hi: 14.35e6, segments: [] },
  ];
  it('names each band over its middle, leaving out one that would overlap a wider one', () => {
    const measure = (s: string) => s.length * 6;
    const wide = Sc.bandLabels(bands, 6e6, 10e3, 1000, measure);
    expect(wide.map((l) => l.text)).toEqual(['40 m', '30 m', '20 m']);
    // Squeezed into 60 px: 30 m between the others doesn't fit.
    const tight = Sc.bandLabels(bands, 6e6, 9e6 / 60, 60, measure);
    expect(tight.length).toBeLessThan(3);
    for (let i = 1; i < tight.length; i++) expect(tight[i]!.x).toBeGreaterThanOrEqual(tight[i - 1]!.x + tight[i - 1]!.w);
  });
});

describe('time ticks', () => {
  it('labels UTC at a round step at least 48 px apart', () => {
    const t0 = Date.UTC(2026, 11, 22, 10, 0, 0) / 1000;
    const { ticks, step } = Sc.timeTicks(t0, t0 + 3600, 600 / 3600);
    expect(step).toBe(300);
    expect(ticks.filter((t) => t.major)[1]!.label).toBe('10:05');
    const fine = Sc.timeTicks(t0, t0 + 60, 10);
    expect(fine.step).toBe(5);
    expect(fine.ticks.find((t) => t.major && t.t === t0 + 5)!.label).toBe('10:00:05');
    expect(fine.ticks.some((t) => !t.major)).toBe(true);
  });
});
