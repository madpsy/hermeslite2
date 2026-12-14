import { describe, expect, it } from 'vitest';
import * as C from './calib';

describe('S-units', () => {
  it('puts S9 at −73 dBm on HF, 6 dB a unit, dB over S9 above it', () => {
    expect(C.sUnits(-73, 14e6).label).toBe('S9');
    expect(C.sUnits(-79, 14e6).label).toBe('S8');
    expect(C.sUnits(-79.1, 14e6).label).toBe('S7');
    expect(C.sUnits(-121, 7e6).label).toBe('S1');
    expect(C.sUnits(-140, 7e6).label).toBe('S0');
    expect(C.sUnits(-53, 14e6).label).toBe('S9+20');
    expect(C.sUnits(-72.8, 14e6).label).toBe('S9');
    expect(C.sUnits(-93, 50e6).label).toBe('S9');
    expect(C.sUnits(NaN, 14e6).label).toBe('S0');
  });

  it('spreads the bar from S0 to S9+60', () => {
    expect(C.meterFraction(-127, 14e6)).toBe(0);
    expect(C.meterFraction(-13, 14e6)).toBe(1);
    expect(C.meterFraction(-73, 14e6)).toBeCloseTo(54 / 114, 6);
    expect(C.meterFraction(0, 14e6)).toBe(1);
  });
});

describe('calibration', () => {
  it('finds the standard station tuned', () => {
    expect(C.nearestStandard(10_000_120)).toEqual({ hz: 10e6, names: ['WWV / WWVH', 'BPM'] });
    expect(C.nearestStandard(7_850_000)?.names).toEqual(['CHU']);
    expect(C.nearestStandard(7_074_000)).toBeNull();
  });

  it('corrects the frequency from a measured carrier, and converges', () => {
    // A radio 1.5 ppm fast, uncorrected: WWV at 10 MHz reads 15 Hz low.
    const fast = 1500; // ppb
    const read = (ppb: number) => 10e6 * (1 - (fast - ppb) * 1e-9);
    let ppb = 0;
    ppb = C.ppbFrom(ppb, read(ppb), 10e6);
    expect(ppb).toBeCloseTo(1500, 0);
    // A second pass changes (almost) nothing.
    expect(C.ppbFrom(ppb, read(ppb), 10e6)).toBeCloseTo(ppb, 0);
    // Slow radio, partly corrected already.
    expect(C.ppbFrom(-200, 10e6 * (1 + 300e-9), 10e6)).toBeCloseTo(-500, 3);
  });

  it('trims the S-meter to a generator, and the median ignores a stray reading', () => {
    expect(C.trimFrom(0, -76.5, -73)).toBeCloseTo(3.5, 6);
    expect(C.trimFrom(3.5, -73.2, -73)).toBeCloseTo(3.7, 6);
    const s = new C.Sampler();
    for (const v of [-73.1, -72.9, -73.0, -40, -73.05, NaN, -72.95]) s.add(v);
    expect(s.count).toBe(6);
    expect(s.median()).toBeCloseTo(-73.0, 1); // (−72.975: the middle two of six)
    expect(s.spread()).toBeLessThan(0.2);
  });
  it('reads dBFS at the ADC from dBm: the LNA adds, the trim and the full scale take away', () => {
    expect(C.dbfs(-73, 20, 0)).toBe(-56);
    expect(C.dbfs(-73, 20, 1.5)).toBe(-57.5);
    expect(C.dbfs(3, 0, 0)).toBe(0);
    expect(C.dbfsFraction(-60)).toBe(0.5);
    expect(C.dbfsFraction(10)).toBe(1);
    expect(C.snrFraction(30)).toBe(0.5);
    expect(C.snrFraction(NaN)).toBe(0);
  });
});
