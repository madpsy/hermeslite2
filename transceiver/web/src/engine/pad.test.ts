import { describe, expect, it } from 'vitest';
import { marksBy, nextSpot, pageAt, placeOf, range, spanText, stepIn, ZOOMS, zoomTo } from './pad';

describe('the pad’s barrels', () => {
  const w = [1800, 2400, 2700, 3000];
  it('step along their values, to the ends', () => {
    expect(stepIn(w, 2400, 1)).toBe(2700);
    expect(stepIn(w, 2400, -1)).toBe(1800);
    expect(stepIn(w, 2400, 9)).toBe(3000);
    expect(stepIn(w, 2400, -9)).toBe(1800);
    expect(stepIn(w, 2400, 0)).toBe(2400);
    expect(stepIn([], 5, 1)).toBe(5);
  });
  it('step from between two values to the next one, not past it', () => {
    expect(stepIn(w, 2650, 1)).toBe(2700);
    expect(stepIn(w, 2650, -1)).toBe(2400);
    expect(stepIn(w, 2450, 1)).toBe(2700);
    expect(stepIn(w, 2450, -1)).toBe(2400);
    expect(placeOf(w, 2650)).toBe(2);
  });
  it('have even values', () => {
    expect(range(0, 100, 25)).toEqual([0, 25, 50, 75, 100]);
    expect(range(-10, 40, 2)).toHaveLength(26);
  });
  it('zoom in to the right', () => {
    expect([...ZOOMS].sort((a, b) => a - b)).toEqual([...ZOOMS]);
    expect(stepIn(ZOOMS, -200e3, 1)).toBe(-100e3);
    expect([38.4e6, 2e6, 1.5e6, 385e3, 5e3].map(spanText)).toEqual(['Full', '2 M', '1.5 M', '385 k', '5 k']);
  });
  it('zoom about the dial, which stays where it is on the screen', () => {
    expect(zoomTo({ center: 14.2e6, span: 200e3 }, 14.25e6, 100e3)).toEqual({ center: 14.225e6, span: 100e3 });
    expect(zoomTo({ center: 14.2e6, span: 200e3 }, 7.1e6, 100e3)).toEqual({ center: 14.2e6, span: 100e3 });
  });
});

describe('the spots by the drum', () => {
  const s = (call: string, hz: number) => ({ call, hz });
  const wide = () => 40;
  it('are where they are on its scale, those in sight', () => {
    const m = marksBy([s('A', 14_201_000), s('B', 14_199_000), s('C', 14_300_000)], 14_200_000, 500, 44, 150, wide);
    expect(m.map((x) => [x.s.call, x.x])).toEqual([['A', 88], ['B', -88]]);
  });
  it('never lie over each other: the nearer the line is kept', () => {
    const m = marksBy([s('FAR', 14_200_400), s('NEAR', 14_200_100)], 14_200_000, 500, 44, 150, wide);
    expect(m.map((x) => x.s.call)).toEqual(['NEAR']);
  });
  it('next ones each way, in the band, not the one tuned', () => {
    const l = [s('ON', 14_200_100), s('UP2', 14_260_000), s('UP', 14_210_000), s('DOWN', 14_190_000), s('OUT', 7_100_000)];
    const go = (d: 1 | -1, at = 14_200_000) => nextSpot(l, at, d, 14e6, 14.35e6, 250)?.call;
    expect([go(1), go(-1), go(1, 14_260_000), go(-1, 14_190_000)]).toEqual(['UP', 'DOWN', undefined, undefined]);
  });
  it('the page a swipe stopped at', () => {
    expect([0, 180, 200, 390, 5000, -20].map((x) => pageAt(x, 374))).toEqual([0, 0, 1, 1, 2, 0]);
    expect(pageAt(10, 0)).toBe(0);
  });
});
