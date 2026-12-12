import { describe, expect, it } from 'vitest';
import { curve, fAt, gains, scale, xAt, type CfcPoint } from './cfcgain';

const pts: CfcPoint[] = [
  { hz: 2000, compressDb: 6, postEqDb: 3 },
  { hz: 1000, compressDb: 0, postEqDb: -9 }, // (out of order, as typed)
];

describe('the CFC’s graph', () => {
  it('the server’s bytes are dB again, at its frequencies', () => {
    expect([...gains(new Uint8Array([0, 96, 136, 255]))]).toEqual([-24, 0, 10, 39.75]);
    expect(fAt(0)).toBe(50);
    expect(fAt(1)).toBeCloseTo(10_000);
    for (const f of [50, 440, 3000, 10_000]) expect(fAt(xAt(f))).toBeCloseTo(f, 3);
  });

  it('the curve goes through the points, straight between them and flat beyond (as the server’s)', () => {
    const c = (f: number) => curve(pts, f, (p) => p.compressDb);
    expect([c(100), c(1000), c(1500), c(2000), c(9000)]).toEqual([0, 0, 3, 6, 6]);
    expect(curve([], 1000, (p) => p.compressDb)).toBe(0);
  });

  it('the scale holds all that’s set', () => {
    const flat = pts.map((p) => ({ ...p, compressDb: 0, postEqDb: 0 }));
    expect(scale(flat, 0, null)).toEqual([-6, 18]);
    const [lo, hi] = scale(pts, 16, 0);
    expect(hi).toBeGreaterThanOrEqual(22);
    expect(lo).toBeLessThanOrEqual(-9);
  });
});
