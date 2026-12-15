import { describe, expect, it } from 'vitest';
import { covColour, covRgb, heatAlpha, heatField, NO_REPORT, SNR_HI, SNR_LO, square, squaresOf } from './coverage';

describe('coverage looks', () => {
  it('the colour scale: violet at the weak end, yellow at the strong, clamped beyond, grey with no report', () => {
    expect(covRgb(SNR_LO)).toEqual([84, 2, 163]);
    expect(covRgb(SNR_HI)).toEqual([240, 249, 33]);
    expect(covRgb(-40)).toEqual(covRgb(SNR_LO));
    expect(covRgb(30)).toEqual(covRgb(SNR_HI));
    // (brighter as it's stronger: the scale's lightness only goes up)
    const lum = (c: number[]) => 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!;
    for (let v = SNR_LO; v < SNR_HI; v++) expect(lum(covRgb(v + 1))).toBeGreaterThanOrEqual(lum(covRgb(v)));
    expect(covColour(null)).toBe(NO_REPORT);
  });
  it('squares: by 4-character square, the best report each; stations without a locator counted apart', () => {
    expect(square('io91wm')).toBe('IO91');
    expect(square('IO')).toBe('');
    const { squares, unplaced } = squaresOf([
      { call: 'G4AAA', grid: 'IO91wm', snr: -12 },
      { call: 'G4BBB', grid: 'IO91', snr: -3 },
      { call: 'DL1AA', grid: 'JO62', snr: null },
      { call: 'XX1XX', grid: '', snr: 0 },
      { call: 'G4CCC', grid: 'IO91aa', snr: null },
    ]);
    expect(unplaced).toBe(1);
    expect(squares.map((s) => [s.sq, s.best, s.calls.map((c) => c.call)])).toEqual([
      ['IO91', -3, ['G4BBB', 'G4AAA', 'G4CCC']],
      ['JO62', null, ['DL1AA']],
    ]);
  });
  it('heat: 1 at a station, falling with distance, nothing past 2.5 spreads; colour by the reports nearby, weighted', () => {
    const cell = 1;
    const f = heatField([{ x: 10.5, y: 10.5, sigma: 2, snr: -20 }], 40, 21, cell);
    const at = (i: number, j: number) => j * 40 + i;
    expect(f.w[at(10, 10)]).toBeCloseTo(1);
    expect(f.w[at(12, 10)]).toBeCloseTo(Math.exp(-0.5));
    expect(f.w[at(16, 10)]).toBe(0);
    expect(f.s[at(10, 10)]! / f.c[at(10, 10)]!).toBeCloseTo(-20);
    // two stations: half-way, the mean of their reports; by each, nearer its own
    const g = heatField([{ x: 10.5, y: 10.5, sigma: 4, snr: -20 }, { x: 18.5, y: 10.5, sigma: 4, snr: 0 }], 40, 21, cell);
    expect(g.s[at(14, 10)]! / g.c[at(14, 10)]!).toBeCloseTo(-10);
    expect(g.s[at(10, 10)]! / g.c[at(10, 10)]!).toBeLessThan(-15);
    // a station with no report: weight, no colour
    const h = heatField([{ x: 5.5, y: 5.5, sigma: 2, snr: null }], 10, 10, cell);
    expect([h.w[55], h.c[55]]).toEqual([1, 0]);
  });
  it('heat opacity: none with nothing near, more solid with more stations, never opaque', () => {
    expect(heatAlpha(0)).toBe(0);
    expect(heatAlpha(1)).toBeGreaterThan(0.6);
    expect(heatAlpha(3)).toBeGreaterThan(heatAlpha(1));
    expect(heatAlpha(100)).toBeLessThanOrEqual(0.85);
  });
});
