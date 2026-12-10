import { describe, expect, it } from 'vitest';
import { BAND_HI, BAND_LO, markX } from './panadapter';

describe('markX: a mark on the overview stays on it', () => {
  const w = 1030;
  const hzpp = (BAND_HI - BAND_LO) / w;
  const at = (hz: number) => markX(Math.round((hz - BAND_LO) / hzpp + 0.5) + 0.5, w);

  it('a receiver at the top of the range (38.4 MHz) shows, inside the canvas', () => {
    const x = at(38.4e6);
    expect(x).not.toBeNull();
    expect(x!).toBeLessThanOrEqual(w);
  });

  it('and one at the bottom (0 Hz)', () => {
    expect(at(0)).not.toBeNull();
    expect(at(0)!).toBeGreaterThanOrEqual(0);
  });

  it('a mark well inside is where it is; one really off the canvas is not drawn', () => {
    expect(markX(500.5, w)).toBe(500.5);
    expect(markX(-20, w)).toBeNull();
    expect(markX(w + 20, w)).toBeNull();
  });
});
