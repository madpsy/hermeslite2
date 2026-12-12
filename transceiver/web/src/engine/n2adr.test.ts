import { describe, expect, it } from 'vitest';
import { cornerHz, gainDb, gainOver, WHOLE_DB } from './n2adr';

describe('the N2ADR board’s filters', () => {
  it('has each corner where its parts put it', () => {
    // (ideal parts between 50 Ω: the high-pass's corner, and each low-pass's just above its bands)
    expect(cornerHz(0x40) / 1e6).toBeCloseTo(2.49, 1);
    const lpf: [number, number][] = [
      [0x01, 2.69],
      [0x02, 5.4],
      [0x04, 9.3],
      [0x08, 17.85],
      [0x10, 26.93],
      [0x20, 37.74],
    ];
    for (const [pin, mhz] of lpf) expect(cornerHz(pin) / 1e6).toBeCloseTo(mhz, 1);
  });

  it('passes its bands and cuts what it is for', () => {
    expect(gainDb(0x40, 1.9e6)).toBeCloseTo(-15.3, 0);
    expect(gainDb(0x40, 3.5e6)).toBeGreaterThan(-0.1);
    expect(gainDb(0x08, 14.2e6)).toBeGreaterThan(-0.2);
    expect(gainDb(0x08, 21.0e6)).toBeLessThan(-30);
    // Two together: their losses add.
    expect(gainDb(0x48, 1.9e6)).toBeCloseTo(gainDb(0x40, 1.9e6) + gainDb(0x08, 1.9e6), 6);
    expect(gainDb(0, 7e6)).toBe(0);
  });

  it('says what they do across a band', () => {
    expect(gainOver(0, 7e6, 7.2e6)).toEqual({ min: 0, max: 0 });
    const m160 = gainOver(0x40, 1.81e6, 2e6);
    expect(m160.min).toBeCloseTo(gainDb(0x40, 1.81e6), 6);
    expect(m160.max).toBeCloseTo(gainDb(0x40, 2e6), 6);
    expect(gainOver(0x44, 7e6, 7.2e6).min).toBeGreaterThan(-WHOLE_DB);
    expect(gainOver(0x04, 14e6, 14.35e6).max).toBeLessThan(-20);
  });
});
