import { describe, expect, it } from 'vitest';
import { bandsIn, onBand } from './BandPick';

const at = (...mhz: number[]) => mhz.map((m) => ({ dialHz: Math.round(m * 1e6) }));

describe('the band choice', () => {
  it('lists the bands heard, longest first, and the one chosen though nothing of it is left', () => {
    expect(bandsIn(at(14.074, 28.074, 7.074, 14.08, 1.84))).toEqual(['160m', '40m', '20m', '10m']);
    expect(bandsIn(at(14.074), '40m')).toEqual(['40m', '20m']);
    expect(bandsIn([])).toEqual([]);
  });
  it('keeps the decodes of the band, each by the dial it was heard on', () => {
    const d = at(14.0956, 7.0386, 14.0956);
    expect(onBand(d, '20m')).toEqual([d[0], d[2]]);
    expect(onBand(d, '')).toBe(d);
  });
});
