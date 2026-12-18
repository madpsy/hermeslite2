import { describe, expect, it } from 'vitest';
import { dialsFor, RADE_DIALS } from './dials';

describe('RADE calling frequencies', () => {
  it('those the radio reaches, in order: the transverters’ only where one covers them', () => {
    expect(RADE_DIALS).toHaveLength(18);
    const hf = dialsFor(() => false);
    expect(hf).toHaveLength(17);
    expect(hf[0]).toBe(1_870_000);
    expect(hf.at(-1)).toBe(28_720_000);
    expect(hf.indexOf(5_368_500)).toBeLessThan(hf.indexOf(5_403_500));
    expect(dialsFor((hz) => hz > 10e9 && hz < 10.5e9).at(-1)).toBe(10_489_640_000);
  });

  it('V2’s, FreeDV 3’s list: below 10 MHz but 60 m, 3 kHz lower (USB)', () => {
    // (FreeDV 3's defaults, ReportingConfiguration.cpp)
    expect(dialsFor(() => true, 2)).toEqual([
      1_867_000, 3_622_000, 3_640_000, 3_690_000, 3_694_000, 3_800_000, 5_368_500, 5_403_500, 7_174_000, 7_194_000, 14_236_000, 14_240_000, 18_118_000, 21_313_000, 24_933_000,
      28_330_000, 28_720_000, 10_489_640_000,
    ]);
  });
});
