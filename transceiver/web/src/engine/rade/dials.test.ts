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
});
