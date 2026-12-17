import { describe, expect, it } from 'vitest';
import { axisFor, decode, hzLabel, maxHzFor } from './txspec';

describe('txspec', () => {
  it('decodes bytes to dBFS at log-spaced middles', () => {
    const p = decode(new Uint8Array([240, 0, 120, 255]), 30, 12000)!;
    expect(Array.from(p.db)).toEqual([0, -120, -60, 7.5]);
    const r = Math.pow(12000 / 30, 1 / 4);
    expect(p.hz[0]).toBeCloseTo(30 * Math.sqrt(r), 2);
    expect(p.hz[3]).toBeCloseTo(12000 / Math.sqrt(r), 0);
  });
  it('is none when empty or the edges are wrong', () => {
    expect(decode(new Uint8Array(), 30, 12000)).toBeNull();
    expect(decode(undefined, 30, 12000)).toBeNull();
    expect(decode(new Uint8Array([1]), 0, 0)).toBeNull();
  });
  it('scales the top with the passband', () => {
    expect(maxHzFor(3000)).toBe(4000);
    expect(maxHzFor(4000)).toBe(5500);
    expect(maxHzFor(20000)).toBe(12000);
  });
  it("spans the passband: a little either side of its edges", () => {
    const [a, b] = axisFor(50, 4000);
    expect(a).toBeCloseTo(50 / 1.12);
    expect(b).toBeCloseTo(4480);
    // (the same margin each side, on the log axis)
    expect(50 / a).toBeCloseTo(b / 4000);
    expect(axisFor(0, 5000)[0]).toBe(30);
    expect(axisFor(0, 5000)[1]).toBeCloseTo(5600);
    expect(axisFor(0, 20000)[1]).toBe(12000);
    expect(axisFor(1000, 1100)[1]).toBeCloseTo((1000 / 1.12) * 4);
  });
  it('labels frequencies short', () => {
    expect([50, 300, 2700, 4000, 2950, 10000].map(hzLabel)).toEqual(['50', '300', '2.7k', '4k', '3k', '10k']);
  });
});
