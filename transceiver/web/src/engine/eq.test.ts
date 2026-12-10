import { describe, expect, it } from 'vitest';
import * as eq from './eq';

describe('eq', () => {
  it('a peak and a shelf do what they say', () => {
    const b = eq.parametricFlat();
    b[0]!.gain = 12;
    b[3]!.gain = -9;
    expect(eq.response(b, 1500)).toBeCloseTo(-9, 0);
    expect(eq.response(b, 30)).toBeCloseTo(12, 0);
    expect(Math.abs(eq.response(eq.parametricFlat(), 1000))).toBeLessThan(1e-9);
  });
  it('the graphic EQ reads its faders at every centre (as the server solves it)', () => {
    const faders = [0, 0, 0, 0, 0, 10, 0, 0, 0, 0];
    const r = eq.graphicBands(faders);
    eq.GRAPHIC_HZ.forEach((f, i) => expect(eq.response(r, f)).toBeCloseTo(faders[i]!, 1));
    const tilt = eq.GRAPHIC_HZ.map((_, i) => -18 + 4 * i);
    const t = eq.graphicBands(tilt);
    eq.GRAPHIC_HZ.forEach((f, i) => expect(Math.abs(eq.response(t, f) - tilt[i]!)).toBeLessThan(0.3));
  });
  it('switching to graphic keeps the sound', () => {
    const b = eq.parametricFlat();
    b[3]!.gain = 6;
    const g = eq.toGraphic(b);
    expect(g[6]!.gain).toBeGreaterThan(4);
    expect(Math.abs(g[0]!.gain)).toBeLessThan(0.6);
  });
});
