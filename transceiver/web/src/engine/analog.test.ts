import { describe, expect, it } from 'vitest';
import { CN, crossing, deflection, fwdAngle, reflectedShare, revAngle, sAngle, swrCurve, swrOf, SM } from './analog';

describe('cross-needle meter', () => {
  it('deflects with the square root of power', () => {
    expect(deflection(0, 6)).toBe(0);
    expect(deflection(1.5, 6)).toBeCloseTo(0.5);
    expect(deflection(60, 6)).toBe(1);
    expect(deflection(1, 0)).toBe(0);
  });

  it('crosses on the face for usual readings', () => {
    for (const ff of [0.3, 0.5, 0.7]) {
      for (const swr of [1, 1.5, 2, 3]) {
        const fr = Math.min(1, ff * Math.sqrt(reflectedShare(swr) * CN.REV));
        const p = crossing(ff, fr)!;
        expect(p.x).toBeGreaterThanOrEqual(0);
        expect(p.x).toBeLessThanOrEqual(CN.W);
        expect(p.y).toBeGreaterThanOrEqual(0);
        expect(p.y).toBeLessThanOrEqual(CN.H);
      }
    }
  });

  it('crosses where both needles are: on each needle line', () => {
    const p = crossing(0.6, 0.3)!;
    const onLine = (px: number, py: number, deg: number) => {
      const a = (deg * Math.PI) / 180;
      return Math.abs((p.x - px) * Math.sin(a) + (p.y - py) * Math.cos(a));
    };
    expect(onLine(CN.E, CN.H + CN.D, fwdAngle(0.6))).toBeLessThan(1e-6);
    expect(onLine(CN.W - CN.E, CN.H + CN.D, revAngle(0.3))).toBeLessThan(1e-6);
  });

  it('prints curves that read their SWR', () => {
    expect(swrOf(4, 0)).toBe(1);
    expect(swrOf(4, 4 * reflectedShare(2))).toBeCloseTo(2, 6);
    for (const s of [1.5, 2, 3]) {
      const c = swrCurve(s);
      expect(c.length).toBeGreaterThan(5);
    }
    // Higher SWR lies further left (the reflected needle swung further).
    const at = (s: number) => swrCurve(s).at(-1)!.x;
    expect(at(3)).toBeLessThan(at(2));
    expect(at(2)).toBeLessThan(at(1.5));
  });
});

describe('analog S-meter', () => {
  it('sweeps symmetrically, S0 left, S9+60 right', () => {
    expect(sAngle(0)).toBe(90 + SM.SPAN);
    expect(sAngle(1)).toBe(90 - SM.SPAN);
    expect(sAngle(0.5)).toBe(90);
    expect(sAngle(2)).toBe(90 - SM.SPAN);
  });
});
