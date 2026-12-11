import { describe, expect, it } from 'vitest';
import { ampOut, PeakHold, powerScale, swrPos } from './meters';

describe('meter scales', () => {
  it('scales power a fifth above the ceiling, on round ticks', () => {
    expect(powerScale(5)).toEqual({ full: 6, ticks: [0, 1, 2, 3, 4, 5, 6] });
    expect(powerScale(1).full).toBeCloseTo(1.2);
    expect(powerScale(100)).toEqual({ full: 120, ticks: [0, 20, 40, 60, 80, 100, 120] });
    expect(powerScale(0).full).toBe(6);
  });
  it('puts SWR on a log scale from 1 to 5', () => {
    expect(swrPos(1)).toBe(0);
    expect(swrPos(NaN)).toBe(0);
    expect(swrPos(5)).toBeCloseTo(1);
    expect(swrPos(2)).toBeCloseTo(0.431, 2);
    expect(swrPos(9)).toBe(1);
  });
  it('holds a peak, then lets it fall no lower than the reading', () => {
    const p = new PeakHold(1000, 0.5);
    expect(p.update(0.8, 0)).toBe(0.8);
    expect(p.update(0.2, 900)).toBe(0.8);
    expect(p.update(0.2, 2000)).toBeCloseTo(0.3); // 1 s past the hold at 0.5/s
    expect(p.update(0.2, 4000)).toBe(0.2);
    expect(p.update(0.9, 4001)).toBe(0.9);
  });
});

describe('a linear amplifier', () => {
  it('its output: the radio\'s power times the gain', () => {
    expect(ampOut(5, 10)).toBeCloseTo(50);
    expect(ampOut(5, 20)).toBeCloseTo(500);
    expect(ampOut(2.5, 13)).toBeCloseTo(49.88, 1);
    expect([ampOut(0, 10), ampOut(-1, 10), ampOut(5, NaN)]).toEqual([0, 0, 0]);
    // its scale: the radio's limit times the gain, with room
    expect(powerScale(ampOut(5, 20)).full).toBe(600);
  });
});
