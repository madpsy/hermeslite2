import { describe, expect, it } from 'vitest';
import { dialFade } from './panadapter';

describe('a passband fades away from its dial', () => {
  const at = (s: [number, number][], x: number) => s.find(([p]) => p === x)![1];

  it('LSB is strongest at its high edge, USB at its low one, mirrored', () => {
    // 2.7 kHz at 10 Hz a pixel, the dial 100 Hz (10 px) outside the near edge
    const lsb = dialFade(100, 370, 380);
    const usb = dialFade(390, 660, 380);
    expect(lsb.map(([p]) => p)).toEqual([0, 1]);
    expect(at(lsb, 1)).toBeGreaterThan(4 * at(lsb, 0));
    expect(at(usb, 0)).toBeCloseTo(at(lsb, 1), 6);
    expect(at(usb, 1)).toBeCloseTo(at(lsb, 0), 6);
  });

  it('AM, FM and CW are strongest in the middle and the same on both sides', () => {
    const am = dialFade(100, 300, 200);
    expect(am.map(([p]) => p)).toEqual([0, 0.5, 1]);
    expect(at(am, 0.5)).toBeGreaterThan(at(am, 0));
    expect(at(am, 0)).toBeCloseTo(at(am, 1), 6);
  });

  it('off to one side, the near edge is the stronger', () => {
    const s = dialFade(100, 300, 150);
    expect(at(s, 0)).toBeGreaterThan(at(s, 1));
    expect(s.every(([p, k]) => p >= 0 && p <= 1 && k > 0)).toBe(true);
  });

  it('narrower than a pixel: still a gradient', () => {
    for (const [p, k] of dialFade(100, 100.2, 101)) expect(Number.isFinite(p) && Number.isFinite(k)).toBe(true);
  });
});
