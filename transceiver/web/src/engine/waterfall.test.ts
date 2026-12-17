import { describe, expect, it } from 'vitest';
import { rowInterval } from './waterfall';

describe('the time between waterfall rows', () => {
  it('starts from the first gap and eases towards later ones', () => {
    expect(rowInterval(0, 100, 0)).toBe(100);
    expect(rowInterval(100, 110, 100)).toBeCloseTo(102);
  });
  it('takes another rate at once when two gaps agree on it', () => {
    // (one late line is eased in; a second at the new spacing is the new rate)
    expect(rowInterval(100, 200, 100)).toBeCloseTo(120);
    expect(rowInterval(120, 200, 200)).toBe(200);
  });
  it("doesn't count a pause", () => {
    expect(rowInterval(100, 5000, 100)).toBe(100);
    expect(rowInterval(100, 0, 100)).toBe(100);
  });
});
